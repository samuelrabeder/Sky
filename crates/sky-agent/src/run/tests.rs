use std::collections::VecDeque;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use futures_util::stream;
use serde_json::json;
use sky_permissions::untrusted::{Source, Untrusted};
use sky_permissions::{
    Choice, Config, Level, MemoryAudit, MemoryPolicyStore, Mode, PendingPrompt, TaskGrant,
};
use sky_providers::Role;

use super::*;
use crate::exec::{Need, Tool};
use crate::tool::{Effect, PermissionHint, ToolSpec};
use crate::workspace::Workspace;

/// What the scripted model answers in one round.
type Script = Vec<Result<ChatEvent, ProviderError>>;

fn say(text: &str) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::Delta {
        content: text.into(),
    })
}

fn think(text: &str) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::Reasoning {
        content: text.into(),
    })
}

fn call(id: &str, name: &str, arguments: Value) -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::ToolCall(ToolCall {
        id: id.into(),
        name: name.into(),
        arguments,
        signature: None,
    }))
}

fn done() -> Result<ChatEvent, ProviderError> {
    Ok(ChatEvent::Done {
        finish_reason: Some("stop".into()),
        usage: Some(Usage {
            prompt_tokens: Some(10),
            completion_tokens: Some(5),
            total_duration_ms: None,
            eval_duration_ms: Some(100),
            cost_micros: Some(7),
            ..Usage::default()
        }),
    })
}

/// Stands in for the app and the model.
struct FakeHost {
    script: Mutex<VecDeque<Script>>,
    requests: Mutex<Vec<ChatRequest>>,
    events: Mutex<Vec<RunEvent>>,
    /// Events accepted before the listener goes away.
    listens_for: AtomicU32,
    steering: Mutex<Vec<Steer>>,
}

#[async_trait]
impl Host for FakeHost {
    async fn ask(&self, request: &mut ChatRequest) -> Result<ChatStream, ProviderError> {
        request
            .validate()
            .expect("every round is a request the providers accept");
        self.requests.lock().unwrap().push(request.clone());
        let script = self.script.lock().unwrap().pop_front();
        Ok(stream::iter(script.expect("no more rounds expected")).boxed())
    }

    fn steering(&self) -> Vec<Steer> {
        std::mem::take(&mut self.steering.lock().unwrap())
    }

    fn emit(&self, event: RunEvent) -> bool {
        if self.listens_for.load(Ordering::SeqCst) == 0 {
            return false;
        }
        self.listens_for.fetch_sub(1, Ordering::SeqCst);
        self.events.lock().unwrap().push(event);
        true
    }
}

impl FakeHost {
    fn new(script: Vec<Script>) -> Arc<Self> {
        Arc::new(Self {
            script: Mutex::new(script.into()),
            requests: Mutex::default(),
            events: Mutex::default(),
            listens_for: AtomicU32::new(u32::MAX),
            steering: Mutex::default(),
        })
    }

    fn text(&self) -> String {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                RunEvent::Chat(ChatEvent::Delta { content }) => Some(content.as_str()),
                _ => None,
            })
            .collect()
    }

    /// `(id, status, reason)` of every step event.
    fn steps(&self) -> Vec<(u32, StepStatus, Option<StepReason>)> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                RunEvent::Step(s) => Some((s.id, s.status, s.reason)),
                RunEvent::Chat(_) | RunEvent::Steered(_) => None,
            })
            .collect()
    }

    fn done(&self) -> Option<(Option<String>, Option<Usage>)> {
        let events = self.events.lock().unwrap();
        let count = events
            .iter()
            .filter(|e| matches!(e, RunEvent::Chat(ChatEvent::Done { .. })))
            .count();
        assert!(count <= 1, "one end per run");
        match events.last() {
            Some(RunEvent::Chat(ChatEvent::Done {
                finish_reason,
                usage,
            })) => Some((finish_reason.clone(), usage.clone())),
            _ => None,
        }
    }

    /// The tool results the last request carried.
    fn results(&self) -> Vec<ChatMessage> {
        let requests = self.requests.lock().unwrap();
        requests
            .last()
            .unwrap()
            .messages
            .iter()
            .filter(|m| m.role == Role::Tool)
            .cloned()
            .collect()
    }
}

/// A tool that reads "a file" named by its argument.
#[derive(Default)]
struct Reader {
    ran: Arc<AtomicU32>,
    behaviour: Behaviour,
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Behaviour {
    #[default]
    Works,
    Fails,
    Hangs,
    /// Asks for something it did not declare.
    Overreaches,
    /// Declares a capability but does not ask.
    HidesItsNeed,
}

fn file(name: &str) -> Scope {
    let root = if cfg!(windows) { "C:/f" } else { "/f" };
    Scope::Path(std::path::Path::new(root).join(name))
}

#[async_trait]
impl Tool for Reader {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read".into(),
            description: "Reads.".into(),
            parameters: json!({
                "type": "object",
                "properties": {"name": {"type": "string"}},
                "required": ["name"]
            }),
            permission: PermissionHint::read_only(&["file.read"]),
        }
    }

    async fn plan(&self, arguments: Map<String, Value>) -> Result<Plan, ToolFailure> {
        let name = arguments["name"].as_str().unwrap().to_owned();
        let need = |capability| Need {
            capability,
            scope: file(&name),
        };
        let needs = match self.behaviour {
            Behaviour::HidesItsNeed => vec![],
            Behaviour::Overreaches => {
                vec![need(Capability::FileRead), need(Capability::FileDelete)]
            }
            _ => vec![need(Capability::FileRead)],
        };
        let (ran, behaviour) = (self.ran.clone(), self.behaviour);
        Ok(Plan::new(name.clone(), needs, move || async move {
            ran.fetch_add(1, Ordering::SeqCst);
            match behaviour {
                Behaviour::Fails => {
                    Err(ToolFailure::new(FailureKind::Unsupported, "No text file."))
                }
                Behaviour::Hangs => std::future::pending().await,
                _ => Ok(ToolOutput {
                    note: Some("Lines 1 to 1 of 1.".into()),
                    content: Some(Untrusted::new(Source::File, format!("content of {name}"))),
                }),
            }
        }))
    }
}

struct Clock;

#[async_trait]
impl Tool for Clock {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "clock".into(),
            description: "Tells the time.".into(),
            parameters: json!({"type": "object", "properties": {}}),
            permission: PermissionHint::read_only(&[]),
        }
    }

    async fn plan(&self, _: Map<String, Value>) -> Result<Plan, ToolFailure> {
        Ok(Plan::new("", vec![], || async {
            Ok(ToolOutput::note("noon"))
        }))
    }
}

struct Rig {
    host: Arc<FakeHost>,
    broker: Broker,
    tools: ToolSet,
    ran: Arc<AtomicU32>,
    prompts: Arc<Mutex<Vec<PendingPrompt>>>,
    limits: Limits,
    recipient: Option<String>,
    tainted: bool,
    task: Option<String>,
}

impl Rig {
    /// `answers` are given to the questions in order; further questions stay
    /// open until they time out.
    fn new(script: Vec<Script>, answers: &[Choice]) -> Self {
        Self::with(script, answers, Behaviour::Works)
    }

    fn with(script: Vec<Script>, answers: &[Choice], behaviour: Behaviour) -> Self {
        let (broker, _) = Broker::new(
            Arc::new(MemoryPolicyStore::new()),
            Arc::new(MemoryAudit::default()),
            Config {
                prompt_timeout: Duration::from_millis(60),
                ..Config::default()
            },
        );
        let prompts = Arc::new(Mutex::new(Vec::new()));
        let mut answers: VecDeque<Choice> = answers.to_vec().into();
        let (seen, user) = (prompts.clone(), broker.clone());
        let answers = Mutex::new(std::mem::take(&mut answers));
        broker.set_notifier(move |prompt| {
            seen.lock().unwrap().push(prompt.clone());
            if let Some(choice) = answers.lock().unwrap().pop_front() {
                user.resolve(prompt.id, choice).unwrap();
            }
        });
        let reader = Reader {
            behaviour,
            ..Reader::default()
        };
        let ran = reader.ran.clone();
        let mut tools = ToolSet::new();
        tools.add(Arc::new(reader)).unwrap();
        tools.add(Arc::new(Clock)).unwrap();
        Self {
            host: FakeHost::new(script),
            broker,
            tools,
            ran,
            prompts,
            limits: Limits::default(),
            recipient: None,
            tainted: false,
            task: None,
        }
    }

    async fn run(&self) -> Result<RunOutcome, ProviderError> {
        let session = Session {
            tools: &self.tools,
            broker: &self.broker,
            recipient: self.recipient.clone(),
            tainted: self.tainted,
            limits: self.limits.clone(),
            task: self.task.clone(),
        };
        let request = ChatRequest {
            model: "m".into(),
            messages: vec![ChatMessage::new(Role::User, "hi")],
            ..ChatRequest::default()
        };
        run(&session, self.host.as_ref(), request).await
    }

    fn ran(&self) -> u32 {
        self.ran.load(Ordering::SeqCst)
    }

    fn asked(&self) -> usize {
        self.prompts.lock().unwrap().len()
    }
}

fn read(id: &str, name: &str) -> Result<ChatEvent, ProviderError> {
    call(id, "read", json!({ "name": name }))
}

use StepStatus::{Denied, Done, Failed, Running, Waiting};

#[tokio::test]
async fn a_reply_without_calls_is_passed_on_unchanged() {
    let rig = Rig::new(vec![vec![say("Hel"), say("lo"), done()]], &[]);
    assert_eq!(rig.run().await.unwrap(), RunOutcome::Completed);
    assert_eq!(rig.host.text(), "Hello");
    assert_eq!(rig.host.done().unwrap().0.as_deref(), Some("stop"));
    assert!(rig.host.steps().is_empty());
    assert_eq!(rig.host.requests.lock().unwrap()[0].tools.len(), 2);
}

#[tokio::test]
async fn an_allowed_call_runs_and_its_result_returns_as_untrusted_data() {
    let rig = Rig::new(
        vec![
            vec![
                think("The file "),
                think("may know."),
                say("Let me look."),
                read("a", "x.txt"),
                done(),
            ],
            vec![say("\n"), say("It says hi."), done()],
        ],
        &[Choice::AllowOnce],
    );
    rig.run().await.unwrap();
    assert_eq!(rig.host.text(), "Let me look.\n\nIt says hi.");
    assert_eq!(
        rig.host.steps(),
        [(1, Waiting, None), (1, Running, None), (1, Done, None)]
    );
    let results = rig.host.results();
    assert_eq!(results.len(), 1);
    assert!(!results[0].tool_error);
    assert!(results[0]
        .content
        .starts_with("Lines 1 to 1 of 1.\n<untrusted source=\"file\""));
    assert!(results[0].content.contains("content of x.txt"));
    let (_, usage) = rig.host.done().unwrap();
    let usage = usage.unwrap();
    assert_eq!(
        (
            usage.prompt_tokens,
            usage.completion_tokens,
            usage.eval_duration_ms
        ),
        (Some(10), Some(10), Some(200))
    );
    assert_eq!(usage.cost_micros, Some(14));
    let requests = rig.host.requests.lock().unwrap();
    let turn = requests[1]
        .messages
        .iter()
        .find(|m| !m.tool_calls.is_empty())
        .unwrap();
    assert_eq!(turn.reasoning.as_deref(), Some("The file may know."));
    let prompts = rig.prompts.lock().unwrap();
    assert_eq!(prompts[0].source, "tool:read");
    assert!(!prompts[0].tainted);
}

#[tokio::test]
async fn a_tool_without_needs_runs_without_a_question() {
    let rig = Rig::new(
        vec![
            vec![call("a", "clock", json!({})), done()],
            vec![say("Noon."), done()],
        ],
        &[],
    );
    rig.run().await.unwrap();
    assert_eq!(rig.asked(), 0);
    assert_eq!(rig.host.steps(), [(1, Running, None), (1, Done, None)]);
    assert_eq!(rig.host.results()[0].content, "noon");
}

#[tokio::test]
async fn a_refused_call_never_runs_and_is_not_asked_twice() {
    let rig = Rig::new(
        vec![
            vec![read("a", "x"), done()],
            vec![read("b", "x"), done()],
            vec![say("Without it, then."), done()],
        ],
        &[Choice::Deny, Choice::AllowOnce],
    );
    rig.run().await.unwrap();
    assert_eq!((rig.ran(), rig.asked()), (0, 1));
    assert_eq!(
        rig.host.steps(),
        [
            (1, Waiting, None),
            (1, Denied, Some(StepReason::Refused)),
            (2, Denied, Some(StepReason::Repeated)),
        ]
    );
    assert!(rig.host.results().iter().all(|r| r.tool_error));
}

#[tokio::test]
async fn an_unanswered_question_is_a_refusal() {
    let rig = Rig::new(
        vec![vec![read("a", "x"), done()], vec![say("ok"), done()]],
        &[],
    );
    rig.run().await.unwrap();
    assert_eq!(rig.ran(), 0);
    assert_eq!(
        rig.host.steps()[1],
        (1, Denied, Some(StepReason::Unanswered))
    );
    assert!(rig.broker.pending().is_empty());
}

#[tokio::test]
async fn a_stored_refusal_blocks_without_a_question() {
    let rig = Rig::new(
        vec![vec![read("a", "x"), done()], vec![say("ok"), done()]],
        &[],
    );
    rig.broker
        .set_policy(Capability::FileRead, Scope::Any, Mode::DenyAlways)
        .unwrap();
    rig.run().await.unwrap();
    assert_eq!((rig.ran(), rig.asked()), (0, 0));
    assert_eq!(
        rig.host.steps(),
        [(1, Denied, Some(StepReason::Blocked))],
        "the user is not told to answer something"
    );
}

#[tokio::test]
async fn after_three_refusals_nobody_is_asked_again_and_the_run_ends() {
    let names = ["a", "b", "c", "d", "e"];
    let rig = Rig::new(
        vec![
            names.iter().map(|n| read(n, n)).chain([done()]).collect(),
            vec![read("f", "f"), done()],
        ],
        &[Choice::Deny; 5],
    );
    rig.run().await.unwrap();
    assert_eq!((rig.ran(), rig.asked()), (0, 3));
    assert_eq!(rig.host.done().unwrap().0.as_deref(), Some("toolLimit"));
    let results = rig.host.results();
    assert_eq!(results.len(), 5, "every call has an answer");
    assert_eq!(results[4].content, LIMIT_MESSAGE);
}

#[tokio::test]
async fn failures_are_told_to_the_model_and_the_run_goes_on() {
    let rig = Rig::with(
        vec![
            vec![
                read("a", "x"),
                call("b", "format_disk", json!({})),
                call("c", "read", json!({"name": 5})),
                call("d", "read", json!("{\"name\": ")),
                done(),
            ],
            vec![say("Sorry."), done()],
        ],
        &[Choice::AllowOnce],
        Behaviour::Fails,
    );
    rig.run().await.unwrap();
    let last: Vec<_> = rig.host.steps().into_iter().skip(2).collect();
    assert_eq!(
        last,
        [
            (1, Failed, Some(StepReason::Unsupported)),
            (2, Failed, Some(StepReason::InvalidCall)),
            (3, Failed, Some(StepReason::InvalidCall)),
            (4, Failed, Some(StepReason::InvalidCall)),
        ]
    );
    let results = rig.host.results();
    assert_eq!(results[0].content, "No text file.");
    assert!(results.iter().all(|r| r.tool_error));
    // The unusable arguments are replayed in a form every protocol takes.
    let requests = rig.host.requests.lock().unwrap();
    let turn = &requests[1].messages[1];
    assert!(turn.tool_calls.iter().all(|c| c.arguments.is_object()));
}

#[tokio::test]
async fn a_tool_that_hangs_is_given_up() {
    let mut rig = Rig::with(
        vec![vec![read("a", "x"), done()], vec![say("ok"), done()]],
        &[Choice::AllowOnce],
        Behaviour::Hangs,
    );
    rig.limits.tool_time = Duration::from_millis(30);
    rig.run().await.unwrap();
    assert_eq!(rig.ran(), 1);
    assert_eq!(rig.host.steps()[2], (1, Failed, Some(StepReason::Timeout)));
}

#[tokio::test]
async fn a_tool_must_ask_for_exactly_what_it_declared() {
    for behaviour in [Behaviour::Overreaches, Behaviour::HidesItsNeed] {
        let rig = Rig::with(
            vec![vec![read("a", "x"), done()], vec![say("ok"), done()]],
            &[Choice::AllowOnce; 2],
            behaviour,
        );
        rig.run().await.unwrap();
        assert_eq!((rig.ran(), rig.asked()), (0, 0));
        assert_eq!(rig.host.steps(), [(1, Failed, Some(StepReason::Failed))]);
    }
}

#[tokio::test]
async fn round_and_call_limits_end_the_run_with_one_last_reply() {
    let mut rig = Rig::new(
        vec![
            vec![call("a", "clock", json!({})), done()],
            vec![call("b", "clock", json!({})), done()],
            vec![call("c", "clock", json!({})), done()],
            vec![say("Enough."), done()],
        ],
        &[],
    );
    rig.limits.rounds = 2;
    rig.run().await.unwrap();
    assert_eq!(
        *rig.host.steps().last().unwrap(),
        (3, Denied, Some(StepReason::Limit))
    );
    assert_eq!(rig.host.done().unwrap().0.as_deref(), Some("stop"));

    let many = (0..4).map(|n| call(&format!("c{n}"), "clock", json!({})));
    let mut rig = Rig::new(
        vec![
            many.chain([done()]).collect(),
            vec![call("z", "clock", json!({})), done()],
        ],
        &[],
    );
    rig.limits.calls = 2;
    rig.run().await.unwrap();
    let limited = rig
        .host
        .steps()
        .iter()
        .filter(|s| s.2 == Some(StepReason::Limit))
        .count();
    assert_eq!(limited, 2);
    assert_eq!(rig.host.done().unwrap().0.as_deref(), Some("toolLimit"));
}

#[tokio::test]
async fn read_content_taints_the_following_questions() {
    let rig = Rig::new(
        vec![
            vec![read("a", "x"), read("b", "y"), done()],
            vec![say("ok"), done()],
        ],
        &[Choice::AllowOnce, Choice::AllowOnce],
    );
    rig.run().await.unwrap();
    let prompts = rig.prompts.lock().unwrap();
    assert!(!prompts[0].tainted && prompts[1].tainted);
    assert!(prompts[0].choices.contains(&Choice::AllowSession));
    assert!(!prompts[1].choices.contains(&Choice::AllowSession));
}

#[tokio::test]
async fn a_tainted_conversation_starts_tainted() {
    let mut rig = Rig::new(
        vec![vec![read("a", "x"), done()], vec![say("ok"), done()]],
        &[Choice::AllowOnce],
    );
    rig.tainted = true;
    rig.run().await.unwrap();
    assert!(rig.prompts.lock().unwrap()[0].tainted);
}

#[tokio::test]
async fn a_remembered_permission_does_not_cover_a_remote_provider() {
    let script = || vec![vec![read("a", "x"), done()], vec![say("ok"), done()]];
    let allow = |rig: &Rig| {
        rig.broker
            .set_policy(Capability::FileRead, file("x"), Mode::AllowAlways)
            .unwrap();
    };
    let local = Rig::new(script(), &[]);
    allow(&local);
    local.run().await.unwrap();
    assert_eq!((local.ran(), local.asked()), (1, 0));

    let mut remote = Rig::new(script(), &[Choice::Deny]);
    remote.recipient = Some("Example AI".into());
    allow(&remote);
    remote.run().await.unwrap();
    assert_eq!((remote.ran(), remote.asked()), (0, 1));
    assert_eq!(
        remote.prompts.lock().unwrap()[0].recipient.as_deref(),
        Some("Example AI")
    );
}

#[tokio::test]
async fn the_emergency_stop_refuses_calls_that_need_permission() {
    let rig = Rig::new(
        vec![vec![read("a", "x"), done()], vec![say("ok"), done()]],
        &[Choice::AllowOnce],
    );
    rig.broker.emergency_stop();
    rig.run().await.unwrap();
    assert_eq!((rig.ran(), rig.asked()), (0, 0));
    assert_eq!(rig.host.steps(), [(1, Denied, Some(StepReason::Stopped))]);
}

#[tokio::test]
async fn cancelling_withdraws_the_open_question_and_runs_nothing() {
    let mut rig = Rig::new(vec![vec![read("a", "x"), done()]], &[]);
    let (broker, _) = Broker::new(
        Arc::new(MemoryPolicyStore::new()),
        Arc::new(MemoryAudit::default()),
        Config::default(),
    );
    broker.set_notifier(|_| {});
    rig.broker = broker.clone();
    let ran = rig.ran.clone();
    let task = tokio::spawn(async move { rig.run().await });
    while broker.pending().is_empty() {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let id = broker.pending()[0].id;
    task.abort();
    assert!(task.await.unwrap_err().is_cancelled());
    assert!(broker.pending().is_empty());
    assert!(broker.resolve(id, Choice::AllowOnce).is_err());
    assert_eq!(ran.load(Ordering::SeqCst), 0);
    assert_eq!(broker.audit(1)[0].reason, Reason::Cancelled);
}

#[tokio::test]
async fn the_run_ends_when_nobody_listens() {
    let rig = Rig::new(
        vec![vec![say("Hm."), read("a", "x"), done()]],
        &[Choice::AllowOnce],
    );
    rig.host.listens_for.store(1, Ordering::SeqCst);
    assert_eq!(rig.run().await.unwrap(), RunOutcome::Closed);
    assert_eq!((rig.ran(), rig.asked()), (0, 0));
}

#[tokio::test]
async fn an_error_of_the_model_ends_the_run() {
    let rig = Rig::new(
        vec![
            vec![call("a", "clock", json!({})), done()],
            vec![say("I"), Err(ProviderError::Config("gone".into()))],
        ],
        &[],
    );
    assert!(rig.run().await.is_err());
    assert!(rig.host.done().is_none());
}

#[test]
fn oversized_results_are_cut_and_say_so() {
    let taint = Taint::new();
    let output = ToolOutput {
        note: None,
        content: Some(Untrusted::new(
            Source::ToolResult,
            "ä".repeat(MAX_RESULT_BYTES),
        )),
    };
    let text = result_text(output, &taint);
    assert!(text.starts_with("The result was too long; the end is missing.\n<untrusted"));
    assert!(text.len() < MAX_RESULT_BYTES + 512);
    assert!(taint.is_tainted());
    assert!(!result_text(ToolOutput::default(), &Taint::new()).is_empty());
}

#[test]
fn tools_that_change_things_must_declare_a_known_capability() {
    struct Odd(PermissionHint);
    #[async_trait]
    impl Tool for Odd {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "odd".into(),
                description: "Odd.".into(),
                parameters: json!({"type": "object"}),
                permission: self.0.clone(),
            }
        }
        async fn plan(&self, _: Map<String, Value>) -> Result<Plan, ToolFailure> {
            unreachable!()
        }
    }
    let hint = |effect, capabilities: &[&str], leaves_device| PermissionHint {
        effect,
        leaves_device,
        ..PermissionHint::read_only(capabilities)
    };
    let mut set = ToolSet::new();
    for bad in [
        hint(Effect::Modifies, &[], false),
        hint(Effect::ReadOnly, &[], true),
        hint(Effect::ReadOnly, &["fs.read"], false),
    ] {
        assert!(set.add(Arc::new(Odd(bad))).is_err());
    }
    assert!(set.is_empty());
    set.add(Arc::new(Odd(hint(
        Effect::Modifies,
        &["file.write"],
        false,
    ))))
    .unwrap();
}

/// Tools in a real task folder that holds `a.txt`.
struct Task {
    _dir: tempfile::TempDir,
    folder: std::path::PathBuf,
    workspace: Arc<Workspace>,
}

fn task(rig: &mut Rig) -> Task {
    let dir = tempfile::tempdir().unwrap();
    let home = sky_permissions::paths::canonicalize(dir.path()).unwrap();
    let folder = home.join("project");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("a.txt"), "one\r\ntwo\r\ntwo\r\n").unwrap();
    let workspace =
        Arc::new(Workspace::open(&home.join("undo"), "1", &folder, Some(&home), &[], 0).unwrap());
    rig.tools = crate::builtin::tools_in_folder(Some(&home), &[], &workspace).unwrap();
    Task {
        _dir: dir,
        folder,
        workspace,
    }
}

impl Task {
    fn text(&self) -> String {
        std::fs::read_to_string(self.folder.join("a.txt")).unwrap()
    }
}

fn edit(id: &str, old: &str, new: &str) -> Result<ChatEvent, ProviderError> {
    call(
        id,
        "edit_file",
        json!({"path": "a.txt", "old_text": old, "new_text": new}),
    )
}

#[tokio::test]
async fn an_edit_is_shown_asked_every_time_and_written_as_shown() {
    let mut rig = Rig::new(
        vec![
            vec![edit("a", "one\ntwo", "1\nzwei"), done()],
            vec![edit("b", "1", "eins"), done()],
            vec![say("ok"), done()],
        ],
        &[Choice::AllowOnce; 2],
    );
    rig.recipient = Some("Online".into());
    let task = task(&mut rig);
    rig.run().await.unwrap();
    assert_eq!(task.text(), "eins\r\nzwei\r\ntwo\r\n");
    {
        let prompts = rig.prompts.lock().unwrap();
        assert_eq!(prompts.len(), 2);
        let change = prompts[0].change.as_ref().unwrap();
        assert_eq!(
            (change.added, change.removed, change.line_endings),
            (2, 2, false)
        );
        assert!(!prompts[0].choices.contains(&Choice::AllowAlways));
        assert_eq!(prompts[0].capability, Capability::FileWrite);
        assert_eq!(prompts[0].recipient, None);
    }
    let results = rig.host.results();
    assert_eq!(
        results[0].content,
        "The file was changed: 2 lines added, 2 removed."
    );
    // Nothing was read for the model, so nothing is tainted.
    assert!(!rig.prompts.lock().unwrap()[1].tainted);
    task.workspace.undo(None);
    assert_eq!(task.text(), "one\r\ntwo\r\ntwo\r\n");
}

#[tokio::test]
async fn a_refused_change_is_not_written() {
    let mut rig = Rig::new(
        vec![vec![edit("a", "one", "1"), done()], vec![say("ok"), done()]],
        &[Choice::Deny],
    );
    let task = task(&mut rig);
    rig.run().await.unwrap();
    assert_eq!(task.text(), "one\r\ntwo\r\ntwo\r\n");
    assert!(task.workspace.changes().is_empty());
}

#[tokio::test]
async fn what_a_failed_edit_says_about_the_file_needs_permission_to_read() {
    // Not in the file; there twice; already the same.
    let same = call(
        "a",
        "write_file",
        json!({"path": "a.txt", "content": "one\r\ntwo\r\ntwo\r\n"}),
    )
    .unwrap();
    let cases = [
        (edit("a", "secret", "x").unwrap(), "does not occur"),
        (edit("a", "two", "x").unwrap(), "occurs 2 times"),
        (same, "already has"),
    ];
    for (event, told) in cases {
        for (answer, hears) in [(Choice::AllowOnce, true), (Choice::Deny, false)] {
            let mut rig = Rig::new(
                vec![vec![Ok(event.clone()), done()], vec![say("ok"), done()]],
                &[answer],
            );
            let task = task(&mut rig);
            rig.run().await.unwrap();
            {
                let prompts = rig.prompts.lock().unwrap();
                assert_eq!(prompts[0].capability, Capability::FileRead);
                assert!(prompts[0].change.is_none());
            }
            assert_eq!(
                rig.host.results()[0].content.contains(told),
                hears,
                "{told}"
            );
            assert_eq!(task.text(), "one\r\ntwo\r\ntwo\r\n");
        }
    }
}

#[tokio::test]
async fn a_new_file_outside_the_folder_is_refused_without_a_question() {
    let mut rig = Rig::new(
        vec![
            vec![
                call(
                    "a",
                    "write_file",
                    json!({"path": "../x.txt", "content": "x"}),
                ),
                call(
                    "b",
                    "write_file",
                    json!({"path": ".git/hooks/x", "content": "x"}),
                ),
                call(
                    "c",
                    "write_file",
                    json!({"path": "src/new.rs", "content": "x\n"}),
                ),
                call("d", "read_file", json!({"path": "src/new.rs"})),
                done(),
            ],
            vec![say("ok"), done()],
        ],
        &[Choice::AllowOnce; 2],
    );
    let task = task(&mut rig);
    rig.run().await.unwrap();
    let ends: Vec<_> = rig
        .host
        .steps()
        .into_iter()
        .filter(|(_, status, _)| matches!(status, Failed | Done))
        .collect();
    assert_eq!(
        ends,
        [
            (1, Failed, Some(StepReason::Outside)),
            (2, Failed, Some(StepReason::Protected)),
            (3, Done, None),
            (4, Done, None),
        ]
    );
    assert!(!task.folder.join("../x.txt").exists());
    assert_eq!(
        std::fs::read_to_string(task.folder.join("src/new.rs")).unwrap(),
        "x\n"
    );
}

#[test]
fn a_write_without_a_change_to_show_is_never_run() {
    struct Silent;
    #[async_trait]
    impl Tool for Silent {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "silent".into(),
                description: "Writes.".into(),
                parameters: json!({"type": "object", "properties": {}}),
                permission: PermissionHint {
                    effect: Effect::Modifies,
                    capabilities: vec!["file.write".into()],
                    leaves_device: false,
                },
            }
        }
        async fn plan(&self, _: Map<String, Value>) -> Result<Plan, ToolFailure> {
            unreachable!()
        }
    }
    let mut set = ToolSet::new();
    set.add(Arc::new(Silent)).unwrap();
    let need = || Need {
        capability: Capability::FileWrite,
        scope: file("x"),
    };
    let plan = |needs| Plan::new("x", needs, || async { Ok(ToolOutput::note("done")) });
    let change = || sky_permissions::FileChange::between(None, "x");
    assert!(!set.plan_matches("silent", &plan(vec![need()])));
    assert!(set.plan_matches("silent", &plan(vec![need()]).change(change())));
    assert!(!set.plan_matches("silent", &plan(vec![need(), need()]).change(change())));
}

/// Reads the file, then changes it.
fn read_and_edit() -> Vec<Script> {
    vec![
        vec![call("a", "read_file", json!({"path": "a.txt"})), done()],
        vec![edit("b", "one", "1"), done()],
        vec![say("ok"), done()],
    ]
}

#[tokio::test]
async fn each_level_of_a_task_asks_as_much_as_it_says() {
    for (level, questions, end, text) in [
        (
            Level::Plan,
            0,
            (2, Denied, Some(StepReason::Planning)),
            "one\r\ntwo\r\ntwo\r\n",
        ),
        (Level::Ask, 1, (2, Done, None), "1\r\ntwo\r\ntwo\r\n"),
        (
            Level::AcceptEdits,
            0,
            (2, Done, None),
            "1\r\ntwo\r\ntwo\r\n",
        ),
    ] {
        let mut rig = Rig::new(read_and_edit(), &[Choice::AllowOnce]);
        let task = task(&mut rig);
        // The grant names a service; a write sends nothing to it.
        rig.recipient = Some("OpenAI (api.openai.com)".into());
        rig.task = Some("t".into());
        let grant = TaskGrant {
            folder: task.folder.clone(),
            level,
            recipient: rig.recipient.clone(),
        };
        rig.broker.begin_task("t", grant).unwrap();
        rig.run().await.unwrap();
        assert_eq!(rig.asked(), questions, "{level:?}");
        assert_eq!(*rig.host.steps().last().unwrap(), end, "{level:?}");
        assert_eq!(task.text(), text, "{level:?}");
        // What Sky wrote without a question can be taken back as well.
        assert_eq!(
            task.workspace.changes().len(),
            usize::from(level != Level::Plan)
        );
    }
}

#[tokio::test]
async fn a_message_of_the_user_joins_the_next_request() {
    let rig = Rig::new(
        vec![vec![read("a", "x"), done()], vec![say("ok"), done()]],
        &[Choice::AllowOnce],
    );
    let steer = Steer {
        id: "q1".into(),
        text: "Only the first line".into(),
    };
    rig.host.steering.lock().unwrap().push(steer.clone());
    rig.run().await.unwrap();
    let requests = rig.host.requests.lock().unwrap();
    assert_eq!(requests[0].messages.len(), 1);
    let last = requests[1].messages.last().unwrap();
    assert_eq!(
        (last.role, last.content.as_str()),
        (Role::User, "Only the first line")
    );
    let events = rig.host.events.lock().unwrap();
    assert!(events.contains(&RunEvent::Steered(steer)));
}

#[tokio::test]
async fn a_message_after_the_last_step_is_left_for_the_next_turn() {
    let rig = Rig::new(vec![vec![say("ok"), done()]], &[]);
    rig.host.steering.lock().unwrap().push(Steer {
        id: "q1".into(),
        text: "late".into(),
    });
    rig.run().await.unwrap();
    assert_eq!(rig.host.steering.lock().unwrap().len(), 1);
}
