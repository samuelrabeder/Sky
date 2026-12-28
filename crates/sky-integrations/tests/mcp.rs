//! MCP stdio client against the mock server binary, through the host.

use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};
use sky_integration_sdk::{
    CancellationToken, ConnectionStatus, CredentialSlot, Entry, ErrorKind, Manifest,
    PermissionKind, PermissionRequest, Secret,
};
use sky_integrations::builtin::mcp::{extension_factory, LocalServerConfig};
use sky_integrations::{
    ApprovalDecision, ApprovalRequest, Approver, AuditQuery, CallOptions, HostConfig,
    IntegrationHost, IntegrationStore, LaunchRequest, LowRiskOnly, MemoryCredentialStore,
};

const MOCK: &str = env!("CARGO_BIN_EXE_sky-mock-mcp-server");
const ID: &str = "org.test.mock";

struct ApproveAll;

#[async_trait]
impl Approver for ApproveAll {
    async fn approve(&self, r: &ApprovalRequest) -> ApprovalDecision {
        assert!(r.third_party);
        assert!(
            r.risk >= sky_integration_sdk::Risk::Medium,
            "third-party tools are never low risk"
        );
        ApprovalDecision::Approve
    }

    async fn approve_launch(&self, _: &LaunchRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }
}

fn manifest_with(env: &[(&str, &str)]) -> Manifest {
    LocalServerConfig {
        id: ID.into(),
        name: "Mock".into(),
        description: "Mock MCP server".into(),
        command: MOCK.into(),
        args: vec![],
        env: env
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        cwd: None,
        timeout_ms: Some(5_000),
    }
    .into_manifest()
}

fn host(approver: Arc<dyn Approver>) -> IntegrationHost {
    IntegrationHost::with_extension_factory(
        IntegrationStore::open_in_memory().unwrap(),
        Arc::new(MemoryCredentialStore::default()),
        approver,
        HostConfig::default(),
        extension_factory(),
    )
}

async fn running(env: &[(&str, &str)]) -> IntegrationHost {
    let host = host(Arc::new(ApproveAll));
    host.install_extension(manifest_with(env)).await.unwrap();
    host.grant(ID, PermissionKind::Process, MOCK, None).unwrap();
    host.enable(ID).await.unwrap();
    host
}

fn texts(v: &Value) -> Vec<String> {
    v["output"]["content"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["text"].as_str().map(str::to_owned))
        .collect()
}

async fn call(
    host: &IntegrationHost,
    tool: &str,
    args: Value,
) -> Result<Value, sky_integration_sdk::IntegrationError> {
    host.call_tool(ID, tool, args, CallOptions::default())
        .await
        .map(|r| serde_json::to_value(r).unwrap())
}

#[tokio::test]
async fn handshake_tools_and_calls() {
    let host = running(&[]).await;
    let tools = host.list_tools(ID).await.unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "echo",
            "fail",
            "big",
            "add_tool",
            "ask_client",
            "env",
            "slow",
            "crash"
        ],
        "paginated, invalid names dropped"
    );
    assert!(
        tools.iter().all(|t| !t.read_only),
        "server hints are not trusted"
    );

    let r = call(&host, "echo", json!({"text": "hi"})).await.unwrap();
    let t = texts(&r);
    assert_eq!(t[0], "hi");
    assert!(t[1].starts_with("[image omitted"));
    assert_eq!(r["output"]["content"][2]["value"]["echo"], "hi");
    assert_eq!(r["untrusted"], true);

    let r = call(&host, "fail", json!({})).await.unwrap();
    assert_eq!(r["output"]["isError"], true);

    let e = call(&host, "nope", json!({})).await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::NotFound);

    let health = host.check_connection(ID).await.unwrap();
    assert_eq!(health.report.status, ConnectionStatus::Connected);
    assert!(
        health.report.detail.contains("mock-mcp 1.2.3"),
        "{}",
        health.report.detail
    );
    assert_eq!(health.report.remote_version.as_deref(), Some("2025-11-25"));
}

#[tokio::test]
async fn server_requests_are_refused_but_ping_answered() {
    let host = running(&[]).await;
    let r = call(&host, "ask_client", json!({})).await.unwrap();
    assert_eq!(texts(&r)[0], "asked");
    // The connection is still healthy afterwards.
    call(&host, "echo", json!({"text": "again"})).await.unwrap();
}

#[tokio::test]
async fn environment_is_cleared() {
    std::env::set_var("SKY_TEST_SHOULD_NOT_LEAK", "leak");
    let host = running(&[("MOCK_VISIBLE", "yes")]).await;
    let r = call(&host, "env", json!({"name": "SKY_TEST_SHOULD_NOT_LEAK"}))
        .await
        .unwrap();
    assert_eq!(texts(&r)[0], "<unset>");
    let r = call(&host, "env", json!({"name": "MOCK_VISIBLE"}))
        .await
        .unwrap();
    assert_eq!(texts(&r)[0], "yes");
}

#[cfg(unix)]
#[tokio::test]
async fn a_server_without_a_folder_gets_its_own_private_one() {
    use std::os::unix::fs::PermissionsExt;
    let host = running(&[]).await;
    let cwd = |r: Value| std::path::PathBuf::from(texts(&r)[0].clone());
    let first = cwd(call(&host, "env", json!({"name": "$CWD"})).await.unwrap());
    // The server reports its folder with links resolved, and the temp folder
    // is behind one on macOS (/var is a link to /private/var).
    let temp = std::env::temp_dir().canonicalize().unwrap();
    assert_ne!(first, temp, "not the shared temp folder itself");
    assert!(first.starts_with(&temp), "{first:?} is not in {temp:?}");
    assert!(first
        .file_name()
        .unwrap()
        .to_string_lossy()
        .starts_with("sky-mcp-"));
    let mode = std::fs::metadata(&first).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o700);
    assert_eq!(std::fs::read_dir(&first).unwrap().count(), 0, "empty");

    host.disable(ID).await.unwrap();
    assert!(!first.exists(), "removed when the server stops");
    host.enable(ID).await.unwrap();
    let second = cwd(call(&host, "env", json!({"name": "$CWD"})).await.unwrap());
    assert_ne!(first, second, "a new folder per start");
    host.shutdown().await;
    assert!(!second.exists());
}

#[tokio::test]
async fn timeout_and_cancel_send_cancellation() {
    let host = running(&[]).await;
    let started = Instant::now();
    let e = call(&host, "slow", json!({"ms": 20_000}))
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Timeout);
    assert!(started.elapsed() < Duration::from_secs(8));

    let cancel = CancellationToken::new();
    let c = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(100)).await;
        c.cancel();
    });
    let e = host
        .call_tool(
            ID,
            "slow",
            json!({"ms": 20_000}),
            CallOptions {
                cancel: Some(cancel),
                tainted: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Cancelled);
    // A late answer to a cancelled request does not confuse later calls.
    call(&host, "echo", json!({"text": "after"})).await.unwrap();
}

#[tokio::test]
async fn crash_restart_and_output_limit() {
    let host = running(&[]).await;
    let e = call(&host, "crash", json!({})).await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::NotConnected);
    // Next call restarts the server.
    let r = call(&host, "echo", json!({"text": "back"})).await.unwrap();
    assert_eq!(texts(&r)[0], "back");
    let r = call(&host, "big", json!({})).await.unwrap();
    assert_eq!(r["truncated"], true);
}

#[tokio::test]
async fn tools_list_changed_is_picked_up() {
    let host = running(&[]).await;
    call(&host, "add_tool", json!({})).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    let tools = host.list_tools(ID).await.unwrap();
    assert!(tools.iter().any(|t| t.name == "extra"));
}

#[tokio::test]
async fn unsupported_protocol_and_startup_failure() {
    let host = host(Arc::new(ApproveAll));
    host.install_extension(manifest_with(&[("MOCK_PROTOCOL", "1999-01-01")]))
        .await
        .unwrap();
    host.grant(ID, PermissionKind::Process, MOCK, None).unwrap();
    let e = host.enable(ID).await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::Protocol);
    assert!(!host.info(ID).unwrap().enabled);

    let host2 = self::host(Arc::new(ApproveAll));
    host2
        .install_extension(manifest_with(&[("MOCK_EXIT_ON_START", "1")]))
        .await
        .unwrap();
    host2
        .grant(ID, PermissionKind::Process, MOCK, None)
        .unwrap();
    let e = host2.enable(ID).await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::NotConnected);
    assert!(
        e.message.contains("configuration missing"),
        "stderr tail is shown: {}",
        e.message
    );
    assert!(!e.message.contains("mock.log"), "{}", e.message);
}

#[tokio::test]
async fn a_failed_start_leaves_no_secret_in_the_message_or_on_disk() {
    const TOKEN: &str = "tok-0123456789-abcdefghij-0123456789-abcdefghij-0123456789";
    let dir = tempfile::tempdir().unwrap();
    let mut manifest = manifest_with(&[("MOCK_EXIT_ON_START", "1")]);
    manifest.credentials.push(CredentialSlot {
        slot: "token".into(),
        label: "Token".into(),
        description: String::new(),
        required: true,
    });
    manifest.permissions.push(PermissionRequest {
        kind: PermissionKind::Credential,
        scope: Some("token".into()),
        reason: "Sign in".into(),
        required: true,
    });
    if let Entry::McpStdio { credential_env, .. } = &mut manifest.entry {
        credential_env.insert("MOCK_TOKEN".into(), "token".into());
    }
    let host = IntegrationHost::with_extension_factory(
        IntegrationStore::open(&dir.path().join("i.db")).unwrap(),
        Arc::new(MemoryCredentialStore::default()),
        Arc::new(ApproveAll),
        HostConfig::default(),
        extension_factory(),
    );
    host.install_extension(manifest).await.unwrap();
    host.grant(ID, PermissionKind::Process, MOCK, None).unwrap();
    host.grant(ID, PermissionKind::Credential, "token", None)
        .unwrap();
    host.set_credential(ID, "token", Secret::new(TOKEN))
        .unwrap();
    let e = host.enable(ID).await.unwrap_err();
    // The mock prints the token across the place where its line is cut.
    assert!(e.message.contains("xxx [redacted]"), "{}", e.message);
    assert!(e.message.contains("http://proxy:3128"), "{}", e.message);
    drop(host);
    let mut stored = false;
    for file in std::fs::read_dir(dir.path()).unwrap() {
        let bytes = std::fs::read(file.unwrap().path()).unwrap();
        let text = String::from_utf8_lossy(&bytes);
        stored |= text.contains("configuration missing");
        for secret in ["tok-0123", "proxypass"] {
            assert!(!text.contains(secret) && !e.message.contains(secret));
        }
    }
    assert!(
        stored,
        "the message is on disk, so the check means something"
    );
}

/// The user agreed to start the program but not to any tool call.
struct LaunchOnly;

#[async_trait]
impl Approver for LaunchOnly {
    async fn approve(&self, r: &ApprovalRequest) -> ApprovalDecision {
        LowRiskOnly.approve(r).await
    }

    async fn approve_launch(&self, _: &LaunchRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }
}

#[tokio::test]
async fn process_grant_and_approval_are_required() {
    let h = host(Arc::new(LaunchOnly));
    h.install_extension(manifest_with(&[])).await.unwrap();
    assert_eq!(
        h.enable(ID).await.unwrap_err().kind,
        ErrorKind::PermissionDenied
    );
    let e = h
        .grant(ID, PermissionKind::Process, "/bin/sh", None)
        .unwrap_err();
    assert_eq!(
        e.kind,
        ErrorKind::PermissionDenied,
        "only the manifest's own command"
    );
    h.grant(ID, PermissionKind::Process, MOCK, None).unwrap();
    h.enable(ID).await.unwrap();
    let e = h
        .call_tool(ID, "echo", json!({"text": "x"}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(
        e.kind,
        ErrorKind::PermissionDenied,
        "medium risk needs an approver that says yes"
    );
}

#[tokio::test]
async fn install_update_and_uninstall() {
    let host = running(&[]).await;
    // Same entry and permissions: grants kept, but the update stops it.
    let mut same = manifest_with(&[]);
    same.version = "0.0.1".into();
    let out = host.install_extension(same).await.unwrap();
    assert!(!out.grants_reset);
    assert_eq!(host.info(ID).unwrap().grants.len(), 1);
    assert!(!host.info(ID).unwrap().enabled);

    // Changed arguments: grants are revoked.
    let mut changed = manifest_with(&[]);
    if let sky_integration_sdk::Entry::McpStdio { args, .. } = &mut changed.entry {
        args.push("--other".into());
    }
    let out = host.install_extension(changed).await.unwrap();
    assert!(out.grants_reset);
    assert!(host.info(ID).unwrap().grants.is_empty());

    // Built-in ids are reserved.
    let mut builtin_id = manifest_with(&[]);
    builtin_id.id = "sky.github".into();
    assert!(host.install_extension(builtin_id).await.is_err());

    host.uninstall_extension(ID).await.unwrap();
    assert!(host.info(ID).is_err());
    let log = host
        .audit_log(&AuditQuery {
            integration_id: Some(ID.into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(log[0].event, sky_integrations::AuditEvent::Uninstalled);
}

#[tokio::test]
async fn installed_extensions_reload_but_do_not_auto_install() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("integrations.db");
    let make = || {
        IntegrationHost::with_extension_factory(
            IntegrationStore::open(&db).unwrap(),
            Arc::new(MemoryCredentialStore::default()),
            Arc::new(ApproveAll),
            HostConfig::default(),
            extension_factory(),
        )
    };
    {
        let h = make();
        assert!(h.list().is_empty(), "a fresh host has no extensions");
        h.install_extension(manifest_with(&[])).await.unwrap();
        h.grant(ID, PermissionKind::Process, MOCK, None).unwrap();
        h.enable(ID).await.unwrap();
        h.shutdown().await;
    }
    let h = make();
    assert!(h.list().is_empty(), "nothing is loaded implicitly");
    assert!(h.load_installed_extensions().is_empty());
    assert_eq!(h.list().len(), 1);
    assert!(h.restore().await.is_empty());
    call(&h, "echo", json!({"text": "restored"})).await.unwrap();
    h.shutdown().await;
}

/// Records what the user would be asked.
struct RecordLaunch(std::sync::Mutex<Vec<LaunchRequest>>);

#[async_trait]
impl Approver for RecordLaunch {
    async fn approve(&self, _: &ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }

    async fn approve_launch(&self, r: &LaunchRequest) -> ApprovalDecision {
        self.0.lock().unwrap().push(r.clone());
        ApprovalDecision::Deny("not now".into())
    }
}

#[tokio::test]
async fn starting_a_server_asks_with_the_exact_command_folder_and_variable_names() {
    let approver = Arc::new(RecordLaunch(Default::default()));
    let host = host(approver.clone());
    let dir = tempfile::tempdir().unwrap();
    let mut m = LocalServerConfig {
        id: ID.into(),
        name: "Mock".into(),
        description: "Mock".into(),
        command: MOCK.into(),
        args: vec!["--root".into(), "my folder".into()],
        env: [("TOKEN_LIKE".to_string(), "super-secret-value".to_string())].into(),
        cwd: Some(dir.path().to_string_lossy().into_owned()),
        timeout_ms: Some(5_000),
    }
    .into_manifest();
    m.version = "1.0.0".into();
    host.install_extension(m).await.unwrap();
    host.grant(ID, PermissionKind::Process, MOCK, None).unwrap();

    let e = host.enable(ID).await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::PermissionDenied);
    assert!(!host.info(ID).unwrap().enabled);

    let seen = approver.0.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let r = &seen[0];
    assert_eq!(r.command, MOCK);
    assert_eq!(r.args, ["--root", "my folder"]);
    assert_eq!(r.cwd.as_deref(), Some(dir.path().to_str().unwrap()));
    assert_eq!(r.env_names, ["TOKEN_LIKE"]);
    assert_eq!(r.command_line(), format!("{MOCK} --root \"my folder\""));
    let shown = serde_json::to_string(r).unwrap();
    assert!(
        !shown.contains("super-secret-value"),
        "values are never shown"
    );
}

#[tokio::test]
async fn an_approver_without_a_prompt_cannot_start_a_server() {
    let host = host(Arc::new(LowRiskOnly));
    host.install_extension(manifest_with(&[])).await.unwrap();
    host.grant(ID, PermissionKind::Process, MOCK, None).unwrap();
    let e = host.enable(ID).await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::PermissionDenied);
    assert!(e.message.contains("no approval prompt"), "{}", e.message);
}

#[tokio::test]
async fn the_broker_asks_for_shell_execute_on_every_start_and_cannot_remember_it() {
    use sky_permissions::{Broker, Capability, Choice, Config, MemoryAudit, MemoryPolicyStore};
    let (broker, _) = Broker::new(
        Arc::new(MemoryPolicyStore::new()),
        Arc::new(MemoryAudit::new(100)),
        Config::default(),
    );
    let broker = Arc::new(broker);
    broker.set_notifier(|_| {});
    let host = host(Arc::new(sky_integrations::BrokerApprover::new(
        broker.clone(),
    )));
    host.install_extension(manifest_with(&[])).await.unwrap();
    host.grant(ID, PermissionKind::Process, MOCK, None).unwrap();

    for round in 0..2 {
        let h = host.clone();
        let enabling = tokio::spawn(async move { h.enable(ID).await });
        let prompt = loop {
            if let Some(p) = broker.pending().into_iter().next() {
                break p;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        assert_eq!(prompt.capability, Capability::ShellExecute, "round {round}");
        assert!(prompt.summary.contains(MOCK), "{}", prompt.summary);
        // "Always" is not allowed for shell.execute; allow once only.
        broker.resolve(prompt.id, Choice::AllowOnce).unwrap();
        enabling.await.unwrap().unwrap();
        host.disable(ID).await.unwrap();
    }
}

/// Stopping a reply drops the call; the server must hear about it.
#[tokio::test]
async fn a_dropped_call_is_cancelled_at_the_server() {
    let host = running(&[]).await;
    let call_slow = call(&host, "slow", json!({"ms": 4_000}));
    assert!(tokio::time::timeout(Duration::from_millis(300), call_slow)
        .await
        .is_err());
    tokio::time::sleep(Duration::from_millis(300)).await;
    let e = call(&host, "crash", json!({})).await.unwrap_err();
    assert!(e.message.contains("mock: cancelled"), "{}", e.message);
}

/// A stop must reach a server that never finishes its start, and what it
/// started itself (`npx` runs the real server as a child).
#[cfg(unix)]
#[tokio::test]
async fn a_stop_during_the_start_ends_the_server_and_its_children() {
    let alive = |pid: i32| {
        let pid = rustix::process::Pid::from_raw(pid).unwrap();
        rustix::process::test_kill_process(pid).is_ok() && !is_zombie(pid)
    };
    for by_shutdown in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("pid");
        let host = Arc::new(host(Arc::new(ApproveAll)));
        host.install_extension(manifest_with(&[("MOCK_SILENT", file.to_str().unwrap())]))
            .await
            .unwrap();
        host.grant(ID, PermissionKind::Process, MOCK, None).unwrap();
        let starting = tokio::spawn({
            let host = host.clone();
            async move { host.enable(ID).await }
        });
        let child = loop {
            tokio::time::sleep(Duration::from_millis(20)).await;
            if let Some(pid) = std::fs::read_to_string(&file)
                .ok()
                .and_then(|t| t.parse().ok())
            {
                break pid;
            }
        };
        assert!(alive(child));

        let begun = Instant::now();
        if by_shutdown {
            host.shutdown().await;
        } else {
            host.disable(ID).await.unwrap();
        }
        assert!(begun.elapsed() < Duration::from_secs(1));
        // The system needs a moment to take the killed child away.
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(!alive(child), "the child is still running");
        assert_eq!(
            starting.await.unwrap().unwrap_err().kind,
            ErrorKind::Cancelled
        );
        assert!(!host.info(ID).unwrap().enabled);

        // The next start is not cancelled in advance.
        host.install_extension(manifest_with(&[])).await.unwrap();
        host.grant(ID, PermissionKind::Process, MOCK, None).unwrap();
        host.enable(ID).await.unwrap();
        host.shutdown().await;
    }
}

/// Says yes once told to, and reports that it was asked.
#[derive(Default)]
struct ApproveLater {
    asked: tokio::sync::Notify,
    answer: tokio::sync::Notify,
}

#[async_trait]
impl Approver for ApproveLater {
    async fn approve(&self, _: &ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }

    async fn approve_launch(&self, _: &LaunchRequest) -> ApprovalDecision {
        self.asked.notify_one();
        self.answer.notified().await;
        ApprovalDecision::Approve
    }
}

/// The start is not running yet, so only the session can carry the stop.
#[tokio::test]
async fn a_stop_during_the_question_is_not_undone_by_the_answer() {
    let approver = Arc::new(ApproveLater::default());
    let host = host(approver.clone());
    host.install_extension(manifest_with(&[])).await.unwrap();
    host.grant(ID, PermissionKind::Process, MOCK, None).unwrap();
    let stop = async {
        approver.asked.notified().await;
        let answer = async { approver.answer.notify_one() };
        // Polled in this order: the stop is waiting when the answer comes.
        let (stopped, ()) = tokio::join!(biased; host.disable(ID), answer);
        stopped.unwrap();
    };
    let (started, ()) = tokio::join!(host.enable(ID), stop);
    assert_eq!(started.unwrap_err().kind, ErrorKind::Cancelled);
    assert!(!host.info(ID).unwrap().enabled);
}

/// In a container nobody may collect the orphan's exit status.
#[cfg(unix)]
fn is_zombie(pid: rustix::process::Pid) -> bool {
    std::fs::read_to_string(format!("/proc/{}/stat", pid.as_raw_nonzero()))
        .is_ok_and(|stat| stat.rsplit(')').next().is_some_and(|s| s.starts_with(" Z")))
}
