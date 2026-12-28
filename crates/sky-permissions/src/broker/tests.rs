use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::audit::MemoryAudit;
use crate::policy::MemoryPolicyStore;

pub(super) struct Fixture {
    pub(super) broker: Broker,
    store: Arc<MemoryPolicyStore>,
    prompts: Arc<Mutex<Vec<PendingPrompt>>>,
}

fn fixture_with(store: Arc<MemoryPolicyStore>, config: Config) -> Fixture {
    let (broker, warnings) = Broker::new(store.clone(), Arc::new(MemoryAudit::default()), config);
    assert!(warnings.is_empty(), "{warnings:?}");
    let prompts = Arc::new(Mutex::new(Vec::new()));
    let seen = prompts.clone();
    broker.set_notifier(move |p| seen.lock().unwrap().push(p.clone()));
    Fixture {
        broker,
        store,
        prompts,
    }
}

pub(super) fn fixture() -> Fixture {
    fixture_with(Arc::new(MemoryPolicyStore::new()), Config::default())
}

fn file_read(path: &str) -> Request {
    Request::new(Capability::FileRead, Scope::Path(crate::abs(path)))
        .source("test")
        .summary("Read a file")
}

fn keyboard(app: &str) -> Request {
    Request::new(Capability::InputKeyboard, Scope::App(app.into())).source("test")
}

/// Waits until the broker shows a question, then answers it.
async fn answer(f: &Fixture, choice: Choice) -> PendingPrompt {
    for _ in 0..200 {
        let prompt = f.broker.pending().into_iter().next();
        if let Some(prompt) = prompt {
            f.broker.resolve(prompt.id, choice).unwrap();
            return prompt;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("no prompt appeared");
}

async fn ask_and_answer(
    f: &Fixture,
    request: Request,
    choice: Choice,
) -> Result<Authorization, Denial> {
    let broker = f.broker.clone();
    let task = tokio::spawn(async move { broker.authorize(request).await });
    answer(f, choice).await;
    task.await.unwrap()
}

#[tokio::test]
async fn unknown_requests_are_asked_and_allow_once_is_not_remembered() {
    let f = fixture();
    let auth = ask_and_answer(&f, file_read("/home/u/a.txt"), Choice::AllowOnce)
        .await
        .unwrap();
    assert_eq!(auth.reason(), Reason::UserOnce);
    assert!(auth.verify(&f.broker).is_ok());
    assert_eq!(
        f.broker.evaluate(&file_read("/home/u/a.txt")),
        Evaluation::Ask
    );
    assert!(f.broker.policies().is_empty());
    let prompts = f.prompts.lock().unwrap();
    assert_eq!(prompts.len(), 1);
    assert_eq!(prompts[0].summary, "Read a file");
    assert_eq!(prompts[0].choices.len(), 5);
}

#[tokio::test]
async fn allow_session_is_remembered_in_memory_only() {
    let f = fixture();
    ask_and_answer(&f, file_read("/home/u/a.txt"), Choice::AllowSession)
        .await
        .unwrap();
    assert_eq!(
        f.broker.evaluate(&file_read("/home/u/a.txt")),
        Evaluation::Allow(Reason::GrantSession)
    );
    assert!(
        f.store.load().unwrap().0.is_empty(),
        "session grants are not stored"
    );
    // A new broker on the same store (a restart) asks again.
    let restarted = fixture_with(f.store.clone(), Config::default());
    assert_eq!(
        restarted.broker.evaluate(&file_read("/home/u/a.txt")),
        Evaluation::Ask
    );
}

#[tokio::test]
async fn allow_always_is_stored_and_survives_a_restart() {
    let f = fixture();
    ask_and_answer(&f, file_read("/home/u/a.txt"), Choice::AllowAlways)
        .await
        .unwrap();
    let (stored, _) = f.store.load().unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(stored[0].mode, Mode::AllowAlways);
    let restarted = fixture_with(f.store.clone(), Config::default());
    let auth = restarted
        .broker
        .authorize(file_read("/home/u/a.txt"))
        .await
        .unwrap();
    assert_eq!(auth.reason(), Reason::GrantAlways);
    assert!(restarted.prompts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn deny_and_deny_always() {
    let f = fixture();
    let denied = ask_and_answer(&f, file_read("/x"), Choice::Deny)
        .await
        .unwrap_err();
    assert_eq!(denied.reason, Reason::UserDenied);
    assert_eq!(f.broker.evaluate(&file_read("/x")), Evaluation::Ask);

    let denied = ask_and_answer(&f, file_read("/x"), Choice::DenyAlways)
        .await
        .unwrap_err();
    assert_eq!(denied.reason, Reason::UserDeniedAlways);
    // Never asked again.
    let again = f.broker.authorize(file_read("/x")).await.unwrap_err();
    assert_eq!(again.reason, Reason::PolicyDeny);
    assert_eq!(f.prompts.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn ask_always_overrides_a_wider_allow_and_offers_no_remembering() {
    let f = fixture();
    f.broker
        .set_policy(
            Capability::FileRead,
            Scope::Path(crate::abs("/home/u")),
            Mode::AllowAlways,
        )
        .unwrap();
    f.broker
        .set_policy(
            Capability::FileRead,
            Scope::Path(crate::abs("/home/u/private")),
            Mode::AskAlways,
        )
        .unwrap();
    assert_eq!(
        f.broker.evaluate(&file_read("/home/u/notes.txt")),
        Evaluation::Allow(Reason::GrantAlways)
    );
    let broker = f.broker.clone();
    let task =
        tokio::spawn(async move { broker.authorize(file_read("/home/u/private/k.txt")).await });
    let prompt = answer(&f, Choice::AllowOnce).await;
    assert!(prompt.pinned);
    assert_eq!(
        prompt.choices,
        [Choice::AllowOnce, Choice::Deny, Choice::DenyAlways]
    );
    assert!(task.await.unwrap().is_ok());
}

#[tokio::test]
async fn narrower_entries_win_and_deny_wins_ties() {
    let f = fixture();
    let b = &f.broker;
    b.set_policy(Capability::FileRead, Scope::Any, Mode::DenyAlways)
        .unwrap();
    b.set_policy(
        Capability::FileRead,
        Scope::Path(crate::abs("/data")),
        Mode::AllowAlways,
    )
    .unwrap();
    b.set_policy(
        Capability::FileRead,
        Scope::Path(crate::abs("/data/secret")),
        Mode::DenyAlways,
    )
    .unwrap();
    assert_eq!(
        b.evaluate(&file_read("/etc/passwd")),
        Evaluation::Deny(Reason::PolicyDeny)
    );
    assert_eq!(
        b.evaluate(&file_read("/data/a")),
        Evaluation::Allow(Reason::GrantAlways)
    );
    assert_eq!(
        b.evaluate(&file_read("/data/secret/b")),
        Evaluation::Deny(Reason::PolicyDeny)
    );
    // Prefix text is not enough: /datastore is not below /data.
    assert_eq!(
        b.evaluate(&file_read("/datastore/x")),
        Evaluation::Deny(Reason::PolicyDeny)
    );
}

#[tokio::test]
async fn critical_capabilities_cannot_be_remembered() {
    let f = fixture();
    let shell = Request::new(Capability::ShellExecute, Scope::Other("ls".into()));
    assert_eq!(
        f.broker
            .set_policy(Capability::ShellExecute, Scope::Any, Mode::AllowAlways),
        Err(BrokerError::NotRememberable(Capability::ShellExecute))
    );
    assert_eq!(
        f.broker
            .set_policy(Capability::FileDelete, Scope::Any, Mode::AllowSession),
        Err(BrokerError::NotRememberable(Capability::FileDelete))
    );
    // Refusing is always possible.
    f.broker
        .set_policy(Capability::SystemSettings, Scope::Any, Mode::DenyAlways)
        .unwrap();

    let broker = f.broker.clone();
    let task = tokio::spawn(async move { broker.authorize(shell).await });
    for _ in 0..200 {
        if !f.broker.pending().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let prompt = f.broker.pending().remove(0);
    assert_eq!(prompt.risk, Risk::Critical);
    assert_eq!(
        prompt.choices,
        [Choice::AllowOnce, Choice::Deny, Choice::DenyAlways]
    );
    assert_eq!(
        f.broker.resolve(prompt.id, Choice::AllowAlways),
        Err(BrokerError::ChoiceNotOffered)
    );
    f.broker.resolve(prompt.id, Choice::AllowOnce).unwrap();
    assert!(task.await.unwrap().is_ok());
}

#[tokio::test]
async fn a_tampered_store_cannot_pre_approve_critical_actions() {
    let store = Arc::new(MemoryPolicyStore::new());
    store
        .save(&PolicyEntry {
            capability: Capability::ShellExecute,
            scope: Scope::Any,
            mode: Mode::AllowAlways,
            created_at: 0,
        })
        .unwrap();
    store
        .save(&PolicyEntry {
            capability: Capability::FileRead,
            scope: Scope::Any,
            mode: Mode::AllowSession,
            created_at: 0,
        })
        .unwrap();
    let (broker, warnings) =
        Broker::new(store, Arc::new(MemoryAudit::default()), Config::default());
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    let shell = Request::new(Capability::ShellExecute, Scope::Other("rm -rf /".into()));
    assert_eq!(broker.evaluate(&shell), Evaluation::Ask);
    assert_eq!(broker.evaluate(&file_read("/a")), Evaluation::Ask);
}

#[tokio::test]
async fn tainted_requests_cannot_use_remembered_grants_for_high_risk() {
    let f = fixture();
    f.broker
        .set_policy(
            Capability::InputKeyboard,
            Scope::App("editor".into()),
            Mode::AllowAlways,
        )
        .unwrap();
    f.broker
        .set_policy(Capability::MemoryWrite, Scope::Any, Mode::AllowAlways)
        .unwrap();
    assert_eq!(
        f.broker.evaluate(&keyboard("editor")),
        Evaluation::Allow(Reason::GrantAlways)
    );
    assert_eq!(
        f.broker.evaluate(&keyboard("editor").tainted(true)),
        Evaluation::Ask
    );
    // Low-risk grants still apply.
    let memory = Request::new(Capability::MemoryWrite, Scope::Other("note".into())).tainted(true);
    assert_eq!(
        f.broker.evaluate(&memory),
        Evaluation::Allow(Reason::GrantAlways)
    );

    let broker = f.broker.clone();
    let task =
        tokio::spawn(async move { broker.authorize(keyboard("editor").tainted(true)).await });
    let prompt = answer(&f, Choice::AllowOnce).await;
    assert!(prompt.tainted);
    assert_eq!(
        prompt.choices,
        [Choice::AllowOnce, Choice::Deny, Choice::DenyAlways]
    );
    assert_eq!(task.await.unwrap().unwrap().reason(), Reason::UserOnce);
}

#[tokio::test]
async fn emergency_stop_refuses_everything_and_withdraws_questions() {
    let f = fixture();
    f.broker
        .set_policy(Capability::FileRead, Scope::Any, Mode::AllowAlways)
        .unwrap();
    ask_and_answer(&f, keyboard("x"), Choice::AllowSession)
        .await
        .unwrap();
    let issued = f.broker.authorize(file_read("/a")).await.unwrap();

    let broker = f.broker.clone();
    let waiting = tokio::spawn(async move { broker.authorize(keyboard("other")).await });
    for _ in 0..200 {
        if !f.broker.pending().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    f.broker.emergency_stop();
    assert!(f.broker.is_stopped());
    assert_eq!(
        waiting.await.unwrap().unwrap_err().reason,
        Reason::EmergencyStop
    );
    assert_eq!(
        issued.verify(&f.broker).unwrap_err().reason,
        Reason::EmergencyStop
    );
    assert_eq!(
        f.broker.evaluate(&file_read("/a")),
        Evaluation::Deny(Reason::EmergencyStop)
    );
    assert_eq!(
        f.broker
            .authorize(file_read("/a"))
            .await
            .unwrap_err()
            .reason,
        Reason::EmergencyStop
    );
    assert!(f.broker.pending().is_empty());

    f.broker.resume();
    // Permanent grants survive, session grants do not, old approvals stay dead.
    assert_eq!(
        f.broker.evaluate(&file_read("/a")),
        Evaluation::Allow(Reason::GrantAlways)
    );
    assert_eq!(f.broker.evaluate(&keyboard("x")), Evaluation::Ask);
    assert_eq!(
        issued.verify(&f.broker).unwrap_err().reason,
        Reason::Cancelled
    );
}

#[tokio::test]
async fn revoking_takes_effect_immediately() {
    let f = fixture();
    let scope = Scope::Path(crate::abs("/docs"));
    f.broker
        .set_policy(Capability::FileRead, scope.clone(), Mode::AllowAlways)
        .unwrap();
    let auth = f.broker.authorize(file_read("/docs/a")).await.unwrap();
    assert!(f.broker.revoke(Capability::FileRead, &scope).unwrap());
    assert_eq!(
        auth.verify(&f.broker).unwrap_err().reason,
        Reason::Cancelled
    );
    assert_eq!(f.broker.evaluate(&file_read("/docs/a")), Evaluation::Ask);
    assert!(f.store.load().unwrap().0.is_empty());
    assert!(!f.broker.revoke(Capability::FileRead, &scope).unwrap());
}

#[tokio::test]
async fn revoke_all_allows_keeps_refusals() {
    let f = fixture();
    let b = &f.broker;
    b.set_policy(Capability::FileRead, Scope::Any, Mode::AllowAlways)
        .unwrap();
    b.set_policy(Capability::InputMouse, Scope::Any, Mode::AllowSession)
        .unwrap();
    b.set_policy(Capability::AudioRecord, Scope::Any, Mode::DenyAlways)
        .unwrap();
    b.set_policy(Capability::ScreenCapture, Scope::Any, Mode::AskAlways)
        .unwrap();
    assert_eq!(b.revoke_all_allows().unwrap(), 2);
    let modes: Vec<_> = b
        .policies()
        .into_iter()
        .map(|p| (p.capability, p.mode))
        .collect();
    assert_eq!(
        modes,
        [
            (Capability::ScreenCapture, Mode::AskAlways),
            (Capability::AudioRecord, Mode::DenyAlways),
        ]
    );
    assert_eq!(f.store.load().unwrap().0.len(), 2);
}

#[tokio::test]
async fn revoke_capability_and_reset() {
    let f = fixture();
    let b = &f.broker;
    b.set_policy(
        Capability::FileRead,
        Scope::Path(crate::abs("/a")),
        Mode::AllowAlways,
    )
    .unwrap();
    b.set_policy(
        Capability::FileRead,
        Scope::Path(crate::abs("/b")),
        Mode::DenyAlways,
    )
    .unwrap();
    b.set_policy(
        Capability::FileWrite,
        Scope::Path(crate::abs("/a")),
        Mode::AllowSession,
    )
    .unwrap();
    assert_eq!(b.revoke_capability(Capability::FileRead).unwrap(), 2);
    assert_eq!(b.policies().len(), 1);
    b.set_policy(Capability::AudioRecord, Scope::Any, Mode::DenyAlways)
        .unwrap();
    assert_eq!(b.reset().unwrap(), 2);
    assert!(b.policies().is_empty());
    assert!(f.store.load().unwrap().0.is_empty());
}

#[tokio::test]
async fn unanswered_questions_time_out_as_refusals() {
    let f = fixture_with(
        Arc::new(MemoryPolicyStore::new()),
        Config {
            prompt_timeout: Duration::from_millis(50),
            ..Config::default()
        },
    );
    let denied = f.broker.authorize(file_read("/a")).await.unwrap_err();
    assert_eq!(denied.reason, Reason::Timeout);
    assert!(f.broker.pending().is_empty());
    // Answering afterwards fails cleanly.
    let id = f.prompts.lock().unwrap()[0].id;
    assert_eq!(
        f.broker.resolve(id, Choice::AllowOnce),
        Err(BrokerError::NoSuchPrompt)
    );
}

#[tokio::test]
async fn too_many_waiting_questions_are_refused() {
    let f = fixture_with(
        Arc::new(MemoryPolicyStore::new()),
        Config {
            max_pending: 2,
            ..Config::default()
        },
    );
    let mut tasks = Vec::new();
    for i in 0..2 {
        let broker = f.broker.clone();
        tasks.push(tokio::spawn(async move {
            broker.authorize(file_read(&format!("/f{i}"))).await
        }));
    }
    for _ in 0..200 {
        if f.broker.pending().len() == 2 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let refused = f.broker.authorize(file_read("/f9")).await.unwrap_err();
    assert_eq!(refused.reason, Reason::TooManyPrompts);
    for p in f.broker.pending() {
        f.broker.resolve(p.id, Choice::Deny).unwrap();
    }
    for t in tasks {
        assert_eq!(t.await.unwrap().unwrap_err().reason, Reason::UserDenied);
    }
}

#[tokio::test]
async fn without_a_notifier_nothing_is_allowed() {
    let (broker, _) = Broker::new(
        Arc::new(MemoryPolicyStore::new()),
        Arc::new(MemoryAudit::default()),
        Config::default(),
    );
    let denied = broker.authorize(file_read("/a")).await.unwrap_err();
    assert_eq!(denied.reason, Reason::NoPrompter);
    assert!(broker.pending().is_empty());
}

#[tokio::test]
async fn malformed_requests_are_refused_without_asking() {
    let f = fixture();
    for request in [
        Request::new(Capability::FileRead, Scope::Any),
        Request::new(Capability::FileRead, Scope::Path(crate::abs("relative"))),
        Request::new(
            Capability::FileRead,
            Scope::Path(crate::abs("/a/../etc/shadow")),
        ),
        Request::new(Capability::AppLaunch, Scope::App("a\u{0}b".into())),
        Request::new(Capability::AppLaunch, Scope::App(String::new())),
    ] {
        assert_eq!(
            f.broker.evaluate(&request),
            Evaluation::Deny(Reason::InvalidRequest)
        );
        let denied = f.broker.authorize(request).await.unwrap_err();
        assert_eq!(denied.reason, Reason::InvalidRequest);
    }
    assert!(f.prompts.lock().unwrap().is_empty());
}

#[tokio::test]
async fn prompt_text_is_sanitised() {
    let f = fixture();
    let request = Request::new(Capability::AppLaunch, Scope::App("calc".into()))
        .source("auto\u{202E}mation")
        .summary(&format!("Open\u{202E}gpj.exe\nnow {}", "x".repeat(2000)));
    let broker = f.broker.clone();
    let task = tokio::spawn(async move { broker.authorize(request).await });
    let prompt = answer(&f, Choice::Deny).await;
    assert!(!prompt.summary.contains('\u{202E}') && !prompt.summary.contains('\n'));
    assert!(prompt.summary.chars().count() <= MAX_SUMMARY_CHARS + 1);
    assert_eq!(prompt.source, "automation");
    task.await.unwrap().unwrap_err();
}

#[tokio::test]
async fn answers_must_match_an_open_question() {
    let f = fixture();
    assert_eq!(
        f.broker.resolve(42, Choice::AllowOnce),
        Err(BrokerError::NoSuchPrompt)
    );
    let broker = f.broker.clone();
    let task = tokio::spawn(async move { broker.authorize(file_read("/a")).await });
    let prompt = answer(&f, Choice::AllowOnce).await;
    // A second answer to the same question is refused.
    assert_eq!(
        f.broker.resolve(prompt.id, Choice::AllowAlways),
        Err(BrokerError::NoSuchPrompt)
    );
    assert!(task.await.unwrap().is_ok());
    assert!(f.broker.policies().is_empty());
}

#[tokio::test]
async fn a_cancelled_question_is_refused() {
    let f = fixture();
    let broker = f.broker.clone();
    let task = tokio::spawn(async move { broker.authorize(file_read("/a")).await });
    for _ in 0..200 {
        if !f.broker.pending().is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let id = f.broker.pending()[0].id;
    assert!(f.broker.cancel_prompt(id));
    assert_eq!(task.await.unwrap().unwrap_err().reason, Reason::Cancelled);
}

#[tokio::test]
async fn a_failed_save_keeps_the_choice_for_the_session_and_reports_it() {
    let f = fixture();
    f.store.fail_writes(true);
    let broker = f.broker.clone();
    let task = tokio::spawn(async move { broker.authorize(file_read("/a")).await });
    let mut prompt = None;
    for _ in 0..200 {
        prompt = f.broker.pending().into_iter().next();
        if prompt.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let prompt = prompt.unwrap();
    assert!(matches!(
        f.broker.resolve(prompt.id, Choice::AllowAlways),
        Err(BrokerError::Store(_))
    ));
    assert!(task.await.unwrap().is_ok());
    assert_eq!(
        f.broker.evaluate(&file_read("/a")),
        Evaluation::Allow(Reason::GrantSession)
    );
    // A refusal that cannot be saved is still enforced for this run.
    assert!(f
        .broker
        .set_policy(Capability::AudioRecord, Scope::Any, Mode::DenyAlways)
        .is_err());
    let mic = Request::new(Capability::AudioRecord, Scope::Other("mic".into()));
    assert_eq!(
        f.broker.evaluate(&mic),
        Evaluation::Deny(Reason::PolicyDeny)
    );
}

#[tokio::test]
async fn approvals_expire() {
    let f = fixture_with(
        Arc::new(MemoryPolicyStore::new()),
        Config {
            authorization_ttl: Duration::from_millis(20),
            ..Config::default()
        },
    );
    f.broker
        .set_policy(Capability::FileRead, Scope::Any, Mode::AllowAlways)
        .unwrap();
    let auth = f.broker.authorize(file_read("/a")).await.unwrap();
    assert!(auth.verify(&f.broker).is_ok());
    tokio::time::sleep(Duration::from_millis(40)).await;
    assert_eq!(auth.verify(&f.broker).unwrap_err().reason, Reason::Timeout);
}

#[tokio::test]
async fn every_decision_is_audited_without_the_summary() {
    let f = fixture();
    f.broker
        .set_policy(
            Capability::FileRead,
            Scope::Path(crate::abs("/ok")),
            Mode::AllowAlways,
        )
        .unwrap();
    f.broker
        .authorize(file_read("/ok/x").summary("contains SECRET-123"))
        .await
        .unwrap();
    f.broker.emergency_stop();
    f.broker.authorize(file_read("/ok/y")).await.unwrap_err();
    let log = f.broker.audit(10);
    assert_eq!(log.len(), 2);
    assert_eq!(log[0].reason, Reason::EmergencyStop);
    assert!(!log[0].allowed);
    assert_eq!(log[1].reason, Reason::GrantAlways);
    assert_eq!(
        log[1].scope,
        format!("path:{}", crate::abs("/ok/x").display())
    );
    let json = serde_json::to_string(&log).unwrap();
    assert!(!json.contains("SECRET-123"));
    f.broker.clear_audit();
    assert!(f.broker.audit(10).is_empty());
}

#[tokio::test]
async fn session_grant_replaces_a_stored_entry_for_the_same_key() {
    let f = fixture();
    let scope = Scope::Path(crate::abs("/a"));
    f.broker
        .set_policy(Capability::FileRead, scope.clone(), Mode::AllowAlways)
        .unwrap();
    f.broker
        .set_policy(Capability::FileRead, scope.clone(), Mode::AllowSession)
        .unwrap();
    assert!(f.store.load().unwrap().0.is_empty());
    let views = f.broker.policies();
    assert_eq!(views.len(), 1);
    assert_eq!(views[0].mode, Mode::AllowSession);
}

#[tokio::test]
async fn a_requester_that_goes_away_withdraws_its_question() {
    let f = fixture();
    let withdrawn = Arc::new(Mutex::new(Vec::new()));
    let seen = withdrawn.clone();
    f.broker
        .set_withdrawn_notifier(move |id| seen.lock().unwrap().push(id));
    let broker = f.broker.clone();
    let task = tokio::spawn(async move { broker.authorize(file_read("/home/u/a.txt")).await });
    while f.broker.pending().is_empty() {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let id = f.broker.pending()[0].id;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(f.broker.pending().is_empty());
    assert_eq!(*withdrawn.lock().unwrap(), [id]);
    assert_eq!(
        f.broker.resolve(id, Choice::AllowAlways),
        Err(BrokerError::NoSuchPrompt),
        "a late answer grants nothing"
    );
    assert!(f.broker.policies().is_empty());
    let log = f.broker.audit(10);
    assert_eq!(log.len(), 1);
    assert_eq!(log[0].reason, Reason::Cancelled);
    assert!(!log[0].allowed);
}

#[tokio::test]
async fn unanswered_and_cancelled_questions_are_reported_answered_ones_are_not() {
    let f = fixture_with(
        Arc::new(MemoryPolicyStore::new()),
        Config {
            prompt_timeout: Duration::from_millis(30),
            ..Config::default()
        },
    );
    let withdrawn = Arc::new(Mutex::new(Vec::new()));
    let seen = withdrawn.clone();
    f.broker
        .set_withdrawn_notifier(move |id| seen.lock().unwrap().push(id));
    let denied = f
        .broker
        .authorize(file_read("/home/u/a.txt"))
        .await
        .unwrap_err();
    assert_eq!(denied.reason, Reason::Timeout);
    let timed_out = f.prompts.lock().unwrap()[0].id;
    assert_eq!(*withdrawn.lock().unwrap(), [timed_out]);

    let f = fixture();
    let withdrawn = Arc::new(Mutex::new(Vec::new()));
    let seen = withdrawn.clone();
    f.broker
        .set_withdrawn_notifier(move |id| seen.lock().unwrap().push(id));
    ask_and_answer(&f, file_read("/home/u/a.txt"), Choice::Deny)
        .await
        .unwrap_err();
    assert!(withdrawn.lock().unwrap().is_empty());
}

#[tokio::test]
async fn data_for_a_recipient_is_asked_every_time_and_never_remembered() {
    let f = fixture();
    f.broker
        .set_policy(
            Capability::FileRead,
            Scope::Path(crate::abs("/home/u")),
            Mode::AllowAlways,
        )
        .unwrap();
    let local = file_read("/home/u/a.txt");
    assert_eq!(
        f.broker.evaluate(&local),
        Evaluation::Allow(Reason::GrantAlways)
    );
    let remote = local.recipient(Some("Example AI\u{202E} (api.example.com)"));
    assert_eq!(f.broker.evaluate(&remote), Evaluation::Ask);
    ask_and_answer(&f, remote.clone(), Choice::AllowOnce)
        .await
        .unwrap();
    {
        let prompts = f.prompts.lock().unwrap();
        let shown = prompts[0].recipient.as_deref().unwrap();
        assert!(shown.starts_with("Example AI") && shown.ends_with("(api.example.com)"));
        assert!(!shown.contains('\u{202E}'), "display text is cleaned");
        assert_eq!(
            prompts[0].choices,
            [Choice::AllowOnce, Choice::Deny, Choice::DenyAlways]
        );
    }
    // A stored refusal still applies.
    f.broker
        .set_policy(Capability::FileRead, Scope::Any, Mode::DenyAlways)
        .unwrap();
    f.broker
        .revoke(Capability::FileRead, &Scope::Path(crate::abs("/home/u")))
        .unwrap();
    assert_eq!(
        f.broker.evaluate(&remote),
        Evaluation::Deny(Reason::PolicyDeny)
    );
}

#[tokio::test]
async fn a_change_is_shown_and_asked_every_time() {
    let f = fixture();
    let path = Scope::Path(crate::abs("/home/u/project/a.txt"));
    let write = Request::new(Capability::FileWrite, path.clone()).source("test");
    f.broker
        .set_policy(Capability::FileWrite, path, Mode::AllowAlways)
        .unwrap();
    // Without a change the stored entry answers.
    assert!(f.broker.authorize(write.clone()).await.is_ok());

    let change = FileChange::between(Some("a\n"), "b\n");
    let asked = write.change(change.clone());
    let prompt = ask_and_answer_prompt(&f, asked, Choice::AllowOnce).await;
    assert_eq!(prompt.change, Some(change));
    assert_eq!(
        prompt.choices,
        [Choice::AllowOnce, Choice::Deny, Choice::DenyAlways]
    );
    assert_eq!(prompt.timeout_secs, 600);
}

async fn ask_and_answer_prompt(f: &Fixture, request: Request, choice: Choice) -> PendingPrompt {
    let broker = f.broker.clone();
    let task = tokio::spawn(async move { broker.authorize(request).await });
    let prompt = answer(f, choice).await;
    assert!(task.await.unwrap().is_ok());
    prompt
}
