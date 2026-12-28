//! Task grants (ADR 0023): what they answer, and what they never answer.

use super::tests::{fixture, Fixture};
use super::*;

const FOLDER: &str = "/home/u/project";

fn begin(f: &Fixture, level: Level) {
    let grant = TaskGrant {
        folder: crate::abs(FOLDER),
        level,
        recipient: None,
    };
    f.broker.begin_task("t1", grant).unwrap();
}

fn request(capability: Capability, path: &str) -> Request {
    // Everything after the first read is tainted, so that is the normal case.
    Request::new(capability, Scope::Path(crate::abs(path)))
        .tainted(true)
        .task(Some("t1"))
}

fn write(path: &str) -> Request {
    request(Capability::FileWrite, path).change(FileChange::between(Some("a\n"), "b\n"))
}

const GRANTED: Evaluation = Evaluation::Allow(Reason::TaskGrant);
const PLANS: Evaluation = Evaluation::Deny(Reason::TaskPlan);
const INSIDE: &str = "/home/u/project/src/main.rs";

#[test]
fn each_level_answers_reads_and_writes_in_the_folder() {
    let f = fixture();
    let read = request(Capability::FileRead, INSIDE);
    assert_eq!(f.broker.evaluate(&read), Evaluation::Ask);
    for (level, writes) in [
        (Level::Plan, PLANS),
        (Level::Ask, Evaluation::Ask),
        (Level::AcceptEdits, GRANTED),
    ] {
        begin(&f, level);
        assert_eq!(f.broker.evaluate(&read), GRANTED, "{level:?}");
        assert_eq!(f.broker.evaluate(&write(INSIDE)), writes, "{level:?}");
    }
    // Only the task itself has the grant.
    assert_eq!(
        f.broker.evaluate(&read.clone().task(Some("t2"))),
        Evaluation::Ask
    );
    assert_eq!(f.broker.evaluate(&read.task(None)), Evaluation::Ask);
}

#[test]
fn the_grant_ends_at_the_folder() {
    let f = fixture();
    begin(&f, Level::AcceptEdits);
    for path in [
        "/home/u/project2/a.txt",
        "/home/u/a.txt",
        "/home/u/projec",
        "/etc/hosts",
    ] {
        let read = request(Capability::FileRead, path);
        assert_eq!(f.broker.evaluate(&read), Evaluation::Ask, "{path}");
        assert_eq!(f.broker.evaluate(&write(path)), Evaluation::Ask, "{path}");
    }
    begin(&f, Level::Plan);
    assert_eq!(f.broker.evaluate(&write("/home/u/a.txt")), PLANS);
}

#[test]
fn commands_deletions_and_files_that_start_programs_always_ask() {
    let f = fixture();
    begin(&f, Level::AcceptEdits);
    for request in [
        request(Capability::FileDelete, INSIDE),
        request(Capability::ShellExecute, FOLDER),
        // Nothing to show means nothing was compared.
        request(Capability::FileWrite, INSIDE),
        write("/home/u/project/.git/hooks/pre-commit"),
        write("/home/u/project/.github/workflows/ci.yml"),
        write("/home/u/project/.VSCode/tasks.json"),
        write("/home/u/project/sub/.envrc"),
        write("/home/u/project/.forgejo/workflows/ci.yml"),
        write("/home/u/project/.some-assistant/settings.json"),
        write("/home/u/project/.gitignore/hook"),
        write("/home/u/project/mise.toml"),
        write("/home/u/project/sub/Lefthook.yml"),
    ] {
        assert_eq!(f.broker.evaluate(&request), Evaluation::Ask, "{request:?}");
    }
    for path in [".gitignore", "sub/.editorconfig", "a.b/c.d.txt"] {
        let path = format!("{FOLDER}/{path}");
        assert_eq!(f.broker.evaluate(&write(&path)), GRANTED, "{path}");
    }
    begin(&f, Level::Plan);
    for capability in [
        Capability::FileDelete,
        Capability::ShellExecute,
        Capability::InputKeyboard,
        Capability::AppLaunch,
        Capability::SystemSettings,
    ] {
        assert_eq!(f.broker.evaluate(&request(capability, INSIDE)), PLANS);
    }
}

#[test]
fn a_connected_tool_is_asked_about_while_the_task_plans() {
    let f = fixture();
    let scope = Scope::App("integration:mcp.files/write_file".into());
    f.broker
        .set_policy(Capability::AppControl, scope.clone(), Mode::AllowAlways)
        .unwrap();
    let call = Request::new(Capability::AppControl, scope).task(Some("t1"));
    begin(&f, Level::Ask);
    assert_eq!(
        f.broker.evaluate(&call),
        Evaluation::Allow(Reason::GrantAlways)
    );
    begin(&f, Level::Plan);
    assert_eq!(f.broker.evaluate(&call), Evaluation::Ask);
}

#[test]
fn stored_refusals_win_over_the_grant() {
    let f = fixture();
    begin(&f, Level::AcceptEdits);
    let scope = Scope::Path(crate::abs("/home/u/project/secret"));
    let inside = request(Capability::FileRead, "/home/u/project/secret/a.txt");
    f.broker
        .set_policy(Capability::FileRead, scope.clone(), Mode::DenyAlways)
        .unwrap();
    assert_eq!(
        f.broker.evaluate(&inside),
        Evaluation::Deny(Reason::PolicyDeny)
    );
    f.broker
        .set_policy(Capability::FileRead, scope, Mode::AskAlways)
        .unwrap();
    assert_eq!(f.broker.evaluate(&inside), Evaluation::Ask);
}

#[test]
fn another_recipient_is_asked_about() {
    let f = fixture();
    begin(&f, Level::AcceptEdits);
    let cloud = request(Capability::FileRead, INSIDE).recipient(Some("OpenAI (api.openai.com)"));
    assert_eq!(f.broker.evaluate(&cloud), Evaluation::Ask);
    assert!(f
        .broker
        .set_task_recipient("t1", Some("OpenAI (api.openai.com)".into())));
    assert_eq!(f.broker.evaluate(&cloud), GRANTED);
    // Writing sends nothing away.
    assert_eq!(f.broker.evaluate(&write(INSIDE)), GRANTED);
    // The agreement names one service, and staying local needs none.
    let other = request(Capability::FileRead, INSIDE).recipient(Some("Other (example.com)"));
    assert_eq!(f.broker.evaluate(&other), Evaluation::Ask);
}

#[tokio::test]
async fn stop_revoke_and_end_take_the_grant_and_its_approvals_away() {
    type End = fn(&Broker);
    let ends: [End; 6] = [
        |b| b.emergency_stop(),
        |b| assert!(b.end_task("t1")),
        |b| {
            let _ = b.revoke_all_allows().unwrap();
        },
        |b| {
            let _ = b.revoke_capability(Capability::FileRead).unwrap();
        },
        |b| {
            let _ = b.revoke(Capability::FileRead, &Scope::Any).unwrap();
        },
        |b| {
            let _ = b.reset().unwrap();
        },
    ];
    for end in ends {
        let f = fixture();
        begin(&f, Level::AcceptEdits);
        let approval = f.broker.authorize(write(INSIDE)).await.unwrap();
        assert!(approval.verify(&f.broker).is_ok());
        end(&f.broker);
        assert!(approval.verify(&f.broker).is_err());
        assert_eq!(f.broker.task("t1"), None);
        f.broker.resume();
        assert_eq!(f.broker.evaluate(&write(INSIDE)), Evaluation::Ask);
    }
}

#[tokio::test]
async fn a_lower_level_applies_to_an_approval_already_given() {
    let f = fixture();
    begin(&f, Level::AcceptEdits);
    let approval = f.broker.authorize(write(INSIDE)).await.unwrap();
    assert!(f.broker.set_task_level("t1", Level::Plan));
    assert!(approval.verify(&f.broker).is_err());
    assert_eq!(f.broker.evaluate(&write(INSIDE)), PLANS);
    assert!(!f.broker.set_task_level("t2", Level::AcceptEdits));
}

#[test]
fn a_task_needs_an_id_a_free_place_and_no_stop() {
    let f = fixture();
    let grant = || TaskGrant {
        folder: crate::abs(FOLDER),
        level: Level::Ask,
        recipient: None,
    };
    assert!(matches!(
        f.broker.begin_task(" ", grant()),
        Err(BrokerError::InvalidTask)
    ));
    for i in 0..MAX_TASKS {
        f.broker.begin_task(&format!("n{i}"), grant()).unwrap();
    }
    assert!(matches!(
        f.broker.begin_task("one more", grant()),
        Err(BrokerError::TooManyTasks)
    ));
    f.broker.begin_task("n0", grant()).unwrap();
    f.broker.emergency_stop();
    assert!(matches!(
        f.broker.begin_task("n0", grant()),
        Err(BrokerError::Stopped)
    ));
}

/// A dot in the path to the folder says nothing about the files in it.
#[test]
fn a_task_folder_below_a_hidden_folder_is_an_ordinary_one() {
    let f = fixture();
    let grant = TaskGrant {
        folder: crate::abs("/home/u/.work/project"),
        level: Level::AcceptEdits,
        recipient: None,
    };
    f.broker.begin_task("t1", grant).unwrap();
    let request = write("/home/u/.work/project/a.txt");
    assert_eq!(f.broker.evaluate(&request), GRANTED);
}

#[tokio::test]
async fn a_late_yes_does_not_count_once_the_task_only_plans() {
    for (level, choice, expected) in [
        (Level::Plan, Choice::AllowOnce, Err(Reason::TaskPlan)),
        (Level::Plan, Choice::Deny, Err(Reason::UserDenied)),
        (Level::AcceptEdits, Choice::AllowOnce, Ok(Reason::UserOnce)),
    ] {
        let f = fixture();
        f.broker.set_notifier(|_| {});
        begin(&f, Level::Ask);
        let answer = async {
            while f.broker.pending().is_empty() {
                tokio::task::yield_now().await;
            }
            let id = f.broker.pending()[0].id;
            assert!(f.broker.set_task_level("t1", level));
            f.broker.resolve(id, choice).unwrap();
        };
        let (result, ()) = tokio::join!(f.broker.authorize(write(INSIDE)), answer);
        let result = result.map(|a| a.reason).map_err(|d| d.reason);
        assert_eq!(result, expected);
    }
}
