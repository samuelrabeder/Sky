//! Host lifecycle, permissions, limits and activity log.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{json, Value};
use sky_integration_sdk::{
    CancellationToken, ConnectionReport, ConnectionStatus, CredentialSlot, Entry, ErrorKind,
    FsAccess, Integration, IntegrationContext, IntegrationError, Manifest, PermissionKind,
    PermissionRequest, Risk, Secret, ToolOutput, ToolSpec, MANIFEST_SCHEMA_VERSION,
};
use sky_integrations::builtin::filesystem::FilesystemIntegration;
use sky_integrations::{
    ApprovalDecision, ApprovalRequest, Approver, AuditEvent, AuditQuery, BrokerApprover,
    CallOptions, HostConfig, IntegrationHost, IntegrationStore, LowRiskOnly, MemoryCredentialStore,
    Recheck,
};

struct ApproveAll;

#[async_trait]
impl Approver for ApproveAll {
    async fn approve(&self, _: &ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Approve
    }
}

/// A test integration with misbehaving tools.
struct Probe {
    manifest: Manifest,
}

impl Probe {
    fn new() -> Self {
        Self {
            manifest: Manifest {
                schema_version: MANIFEST_SCHEMA_VERSION,
                id: "org.test.probe".into(),
                name: "Probe".into(),
                version: "1.0.0".into(),
                description: "Test integration".into(),
                author: None,
                license: None,
                homepage: None,
                sdk: "^1.0".into(),
                entry: Entry::Builtin,
                permissions: vec![
                    PermissionRequest {
                        kind: PermissionKind::Network,
                        scope: Some("example.com".into()),
                        reason: "Talk to example.com".into(),
                        required: true,
                    },
                    PermissionRequest {
                        kind: PermissionKind::Credential,
                        scope: Some("token".into()),
                        reason: "Authenticate".into(),
                        required: false,
                    },
                ],
                credentials: vec![CredentialSlot {
                    slot: "token".into(),
                    label: "Token".into(),
                    description: String::new(),
                    required: false,
                }],
                timeout_ms: None,
            },
        }
    }
}

fn spec(name: &str, risk: Risk) -> ToolSpec {
    ToolSpec {
        name: name.into(),
        description: name.into(),
        input_schema: json!({"type": "object"}),
        risk,
        read_only: risk == Risk::Low,
        requires: vec![PermissionKind::Network],
        timeout_ms: None,
    }
}

#[async_trait]
impl Integration for Probe {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }
    fn tools(&self) -> Vec<ToolSpec> {
        vec![
            spec("ok", Risk::Low),
            spec("sleep", Risk::Low),
            spec("panic", Risk::Low),
            spec("leak", Risk::Low),
            spec("big", Risk::Low),
            spec("risky", Risk::High),
            spec("check_host", Risk::Low),
        ]
    }
    async fn check_connection(
        &self,
        ctx: &IntegrationContext,
    ) -> Result<ConnectionReport, IntegrationError> {
        ctx.require_host("example.com")?;
        Ok(ConnectionReport::new(ConnectionStatus::Connected, "fine"))
    }
    async fn call_tool(
        &self,
        ctx: &IntegrationContext,
        tool: &str,
        _args: Value,
    ) -> Result<ToolOutput, IntegrationError> {
        match tool {
            "ok" | "risky" => {
                ctx.note("target-1");
                Ok(ToolOutput::text("ok"))
            }
            "sleep" => {
                tokio::time::sleep(Duration::from_secs(10)).await;
                Ok(ToolOutput::text("late"))
            }
            "panic" => panic!("probe panic"),
            "leak" => {
                let token = ctx
                    .secret("token")?
                    .map(|s| s.expose().to_owned())
                    .unwrap_or_default();
                if _args.get("fail").is_some() {
                    return Err(IntegrationError::internal(format!("failed with {token}")));
                }
                Ok(ToolOutput {
                    content: vec![sky_integration_sdk::Content::Json {
                        value: json!({"t": token}),
                    }],
                    is_error: false,
                })
            }
            "big" => Ok(ToolOutput::text("y".repeat(10_000))),
            "check_host" => {
                ctx.require_host("example.com")?;
                Ok(ToolOutput::text("allowed"))
            }
            _ => Err(IntegrationError::not_found("no")),
        }
    }
}

fn host_with(approver: Arc<dyn Approver>, config: HostConfig) -> IntegrationHost {
    IntegrationHost::new(
        IntegrationStore::open_in_memory().unwrap(),
        Arc::new(MemoryCredentialStore::default()),
        approver,
        config,
    )
}

async fn probe_host(config: HostConfig) -> IntegrationHost {
    let host = host_with(Arc::new(ApproveAll), config);
    host.register_builtin(Arc::new(Probe::new())).unwrap();
    host.grant(
        "org.test.probe",
        PermissionKind::Network,
        "example.com",
        None,
    )
    .unwrap();
    host.enable("org.test.probe").await.unwrap();
    host
}

const PROBE: &str = "org.test.probe";

#[tokio::test]
async fn starts_disabled_and_enable_requires_grants() {
    let host = host_with(Arc::new(ApproveAll), HostConfig::default());
    host.register_builtin(Arc::new(Probe::new())).unwrap();
    assert!(!host.info(PROBE).unwrap().enabled);
    let e = host.enable(PROBE).await.unwrap_err();
    assert_eq!(e.kind, ErrorKind::PermissionDenied);
    assert!(e.message.contains("network"));
    let e = host
        .call_tool(PROBE, "ok", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::NotEnabled);

    host.grant(PROBE, PermissionKind::Network, "example.com", None)
        .unwrap();
    host.enable(PROBE).await.unwrap();
    let r = host
        .call_tool(PROBE, "ok", Value::Null, CallOptions::default())
        .await
        .unwrap();
    assert!(r.untrusted);
    assert_eq!(r.output, ToolOutput::text("ok"));
}

#[tokio::test]
async fn grants_are_limited_to_manifest_requests() {
    let host = host_with(Arc::new(ApproveAll), HostConfig::default());
    host.register_builtin(Arc::new(Probe::new())).unwrap();
    let folder = tempfile::tempdir().unwrap();
    for (kind, scope) in [
        (PermissionKind::Network, "evil.example"),
        (PermissionKind::Process, "/bin/sh"),
        (PermissionKind::FsRead, folder.path().to_str().unwrap()),
    ] {
        let e = host.grant(PROBE, kind, scope, None).unwrap_err();
        assert_eq!(e.kind, ErrorKind::PermissionDenied, "{kind} {scope}");
    }
    let e = host
        .grant(PROBE, PermissionKind::Network, "https://example.com", None)
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::InvalidInput);
    // Case is normalised.
    host.grant(PROBE, PermissionKind::Network, "EXAMPLE.com", None)
        .unwrap();
}

#[tokio::test]
async fn expired_grant_no_longer_counts() {
    let host = host_with(Arc::new(ApproveAll), HostConfig::default());
    host.register_builtin(Arc::new(Probe::new())).unwrap();
    host.grant(
        PROBE,
        PermissionKind::Network,
        "example.com",
        Some(Duration::from_millis(50)),
    )
    .unwrap();
    host.enable(PROBE).await.unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    let e = host
        .call_tool(PROBE, "ok", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::PermissionDenied);
}

#[tokio::test]
async fn revocation_disables_and_cancels_running_calls() {
    let host = probe_host(HostConfig::default()).await;
    let grant = host.info(PROBE).unwrap().grants[0].clone();
    let h = host.clone();
    let running = tokio::spawn(async move {
        h.call_tool(PROBE, "sleep", json!({}), CallOptions::default())
            .await
    });
    tokio::time::sleep(Duration::from_millis(100)).await;
    let started = Instant::now();
    host.revoke(PROBE, grant.id).await.unwrap();
    let e = running.await.unwrap().unwrap_err();
    assert_eq!(e.kind, ErrorKind::Cancelled);
    assert!(started.elapsed() < Duration::from_secs(2));
    let info = host.info(PROBE).unwrap();
    assert!(!info.enabled, "required permission missing -> disabled");
    assert!(info.last_error.unwrap().contains("missing"));
    assert!(info.grants.is_empty());
}

#[tokio::test]
async fn timeout_cancel_panic_and_busy() {
    let config = HostConfig {
        default_timeout: Duration::from_millis(200),
        max_concurrent_calls: 1,
        ..Default::default()
    };
    let host = probe_host(config).await;

    let started = Instant::now();
    let e = host
        .call_tool(PROBE, "sleep", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Timeout);
    assert!(started.elapsed() < Duration::from_secs(2));

    let cancel = CancellationToken::new();
    let c2 = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(50)).await;
        c2.cancel();
    });
    let e = host
        .call_tool(
            PROBE,
            "sleep",
            json!({}),
            CallOptions {
                cancel: Some(cancel),
                tainted: false,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Cancelled);

    let e = host
        .call_tool(PROBE, "panic", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Internal);

    let h = host.clone();
    let first = tokio::spawn(async move {
        h.call_tool(PROBE, "sleep", json!({}), CallOptions::default())
            .await
    });
    tokio::time::sleep(Duration::from_millis(30)).await;
    let e = host
        .call_tool(PROBE, "ok", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::Unavailable);
    let _ = first.await;
    // The host still works after all of that.
    host.call_tool(PROBE, "ok", json!({}), CallOptions::default())
        .await
        .unwrap();
}

#[tokio::test]
async fn bad_input_and_unknown_tool() {
    let host = probe_host(HostConfig::default()).await;
    let e = host
        .call_tool(PROBE, "ok", json!([1]), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::InvalidInput);
    let e = host
        .call_tool(PROBE, "nope", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::NotFound);
    let e = host
        .call_tool("org.none.here", "ok", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::NotFound);
}

#[tokio::test]
async fn secrets_are_scrubbed_and_never_listed() {
    let host = probe_host(HostConfig::default()).await;
    // Without a credential grant the slot reads as empty.
    let r = host
        .call_tool(PROBE, "leak", json!({}), CallOptions::default())
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&r.output).unwrap()["content"][0]["value"]["t"],
        ""
    );

    host.set_credential(PROBE, "token", Secret::new("s3cr3t-token"))
        .unwrap();
    let r = host
        .call_tool(PROBE, "leak", json!({}), CallOptions::default())
        .await
        .unwrap();
    let text = serde_json::to_string(&r).unwrap();
    assert!(!text.contains("s3cr3t-token"), "{text}");
    assert!(text.contains("[redacted]"));
    let e = host
        .call_tool(PROBE, "leak", json!({"fail": true}), CallOptions::default())
        .await
        .unwrap_err();
    assert!(!e.message.contains("s3cr3t-token"), "{}", e.message);

    let info = host.info(PROBE).unwrap();
    assert!(info.credentials[0].is_set);
    let all = serde_json::to_string(&host.list()).unwrap()
        + &serde_json::to_string(&host.audit_log(&AuditQuery::default()).unwrap()).unwrap();
    assert!(!all.contains("s3cr3t-token"));

    host.remove_credential(PROBE, "token").await.unwrap();
    assert!(!host.info(PROBE).unwrap().credentials[0].is_set);
    assert!(host
        .set_credential(PROBE, "other", Secret::new("x"))
        .is_err());
    assert!(host
        .set_credential(PROBE, "token", Secret::new("a\nb"))
        .is_err());
}

#[tokio::test]
async fn output_is_truncated() {
    let host = probe_host(HostConfig {
        max_output_bytes: 1024,
        ..Default::default()
    })
    .await;
    let r = host
        .call_tool(PROBE, "big", json!({}), CallOptions::default())
        .await
        .unwrap();
    assert!(r.truncated);
    assert!(serde_json::to_string(&r.output).unwrap().len() < 1400);
}

#[tokio::test]
async fn risky_calls_go_through_the_approver() {
    let host = host_with(Arc::new(LowRiskOnly), HostConfig::default());
    host.register_builtin(Arc::new(Probe::new())).unwrap();
    host.grant(PROBE, PermissionKind::Network, "example.com", None)
        .unwrap();
    host.enable(PROBE).await.unwrap();
    host.call_tool(PROBE, "ok", json!({}), CallOptions::default())
        .await
        .unwrap();
    let e = host
        .call_tool(PROBE, "risky", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::PermissionDenied);
    let log = host
        .audit_log(&AuditQuery {
            integration_id: Some(PROBE.into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(log[0].event, AuditEvent::Denied);
    assert_eq!(log[0].tool.as_deref(), Some("risky"));
}

async fn next_prompt(broker: &sky_permissions::Broker) -> sky_permissions::PendingPrompt {
    for _ in 0..300 {
        if let Some(p) = broker.pending().into_iter().next() {
            return p;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no prompt appeared");
}

#[tokio::test]
async fn broker_approver_asks_and_respects_emergency_stop() {
    use sky_permissions::{Broker, Choice, Config, MemoryAudit, MemoryPolicyStore};
    let (broker, _) = Broker::new(
        Arc::new(MemoryPolicyStore::new()),
        Arc::new(MemoryAudit::new(100)),
        Config::default(),
    );
    let broker = Arc::new(broker);
    let host = host_with(
        Arc::new(BrokerApprover::new(broker.clone())),
        HostConfig::default(),
    );
    host.register_builtin(Arc::new(Probe::new())).unwrap();
    host.grant(PROBE, PermissionKind::Network, "example.com", None)
        .unwrap();
    host.enable(PROBE).await.unwrap();

    // Low risk built-in: no prompt.
    host.call_tool(PROBE, "ok", json!({}), CallOptions::default())
        .await
        .unwrap();

    // Without a prompt UI the broker refuses instead of waiting.
    let e = host
        .call_tool(PROBE, "risky", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::PermissionDenied);
    broker.set_notifier(|_| {});

    // High risk: a prompt appears; the user allows once.
    let h = host.clone();
    let call = tokio::spawn(async move {
        h.call_tool(PROBE, "risky", json!({}), CallOptions::default())
            .await
    });
    let prompt = next_prompt(&broker).await;
    assert!(prompt.summary.contains("Probe"));
    broker.resolve(prompt.id, Choice::AllowOnce).unwrap();
    call.await.unwrap().unwrap();

    // Denied by the user.
    let h = host.clone();
    let call = tokio::spawn(async move {
        h.call_tool(PROBE, "risky", json!({}), CallOptions::default())
            .await
    });
    let prompt = next_prompt(&broker).await;
    broker.resolve(prompt.id, Choice::Deny).unwrap();
    assert_eq!(
        call.await.unwrap().unwrap_err().kind,
        ErrorKind::PermissionDenied
    );

    // Emergency stop refuses even low-risk calls.
    broker.emergency_stop();
    let e = host
        .call_tool(PROBE, "ok", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::PermissionDenied);
    broker.resume();
}

/// Approves, but the approval is withdrawn before the tool starts.
struct ApproveThenWithdraw;

#[async_trait]
impl Approver for ApproveThenWithdraw {
    async fn approve(&self, _: &ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::ApproveChecked(Recheck::new(
            || Err("the emergency stop is active".into()),
        ))
    }
}

#[tokio::test]
async fn an_approval_withdrawn_before_the_tool_starts_stops_the_call() {
    let host = host_with(Arc::new(ApproveThenWithdraw), HostConfig::default());
    host.register_builtin(Arc::new(Probe::new())).unwrap();
    host.grant(PROBE, PermissionKind::Network, "example.com", None)
        .unwrap();
    host.enable(PROBE).await.unwrap();
    // "sleep" would take 10 s if it ran.
    let started = std::time::Instant::now();
    let e = host
        .call_tool(PROBE, "sleep", json!({}), CallOptions::default())
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::PermissionDenied);
    assert!(e.message.contains("emergency stop"), "{}", e.message);
    assert!(started.elapsed() < Duration::from_secs(5), "the tool ran");
}

#[tokio::test]
async fn broker_approver_hands_out_a_recheck_that_fails_after_the_emergency_stop() {
    use sky_permissions::{Broker, Choice, Config, MemoryAudit, MemoryPolicyStore};
    let (broker, _) = Broker::new(
        Arc::new(MemoryPolicyStore::new()),
        Arc::new(MemoryAudit::new(100)),
        Config::default(),
    );
    let broker = Arc::new(broker);
    broker.set_notifier(|_| {});
    let approver = Arc::new(BrokerApprover::new(broker.clone()));
    let request = ApprovalRequest {
        integration_id: PROBE.into(),
        integration_name: "Probe".into(),
        tool: "risky".into(),
        tool_description: String::new(),
        risk: Risk::High,
        read_only: false,
        third_party: false,
        tainted: false,
        argument_keys: vec![],
        arguments: String::new(),
    };
    let a = approver.clone();
    let r = request.clone();
    let pending = tokio::spawn(async move { a.approve(&r).await });
    let prompt = next_prompt(&broker).await;
    broker.resolve(prompt.id, Choice::AllowOnce).unwrap();
    let ApprovalDecision::ApproveChecked(recheck) = pending.await.unwrap() else {
        panic!("a broker approval must carry its authorization");
    };
    recheck.run().expect("valid right after the decision");

    broker.emergency_stop();
    assert!(recheck.run().is_err(), "stopped");
    broker.resume();
    assert!(
        recheck.run().is_err(),
        "an approval from before the stop must not come back to life"
    );
}

#[tokio::test]
async fn activity_log_records_lifecycle_and_calls_without_values() {
    let host = probe_host(HostConfig::default()).await;
    host.call_tool(
        PROBE,
        "ok",
        json!({"query": "private words"}),
        CallOptions::default(),
    )
    .await
    .unwrap();
    host.check_connection(PROBE).await.unwrap();
    host.disable(PROBE).await.unwrap();
    let log = host
        .audit_log(&AuditQuery {
            integration_id: Some(PROBE.into()),
            ..Default::default()
        })
        .unwrap();
    let events: Vec<AuditEvent> = log.iter().rev().map(|e| e.event).collect();
    assert_eq!(
        events,
        [
            AuditEvent::Granted,
            AuditEvent::Enabled,
            AuditEvent::ToolCall,
            AuditEvent::ConnectionCheck,
            AuditEvent::Disabled
        ]
    );
    let call = log
        .iter()
        .find(|e| e.event == AuditEvent::ToolCall)
        .unwrap();
    assert!(call.detail.contains("query"), "argument keys are logged");
    assert!(call.detail.contains("target-1"));
    assert!(
        !call.detail.contains("private words"),
        "argument values are not"
    );
    assert!(call.duration_ms.is_some());
}

#[tokio::test]
async fn connection_check_records_health() {
    let host = probe_host(HostConfig::default()).await;
    let h = host.check_connection(PROBE).await.unwrap();
    assert_eq!(h.report.status, ConnectionStatus::Connected);
    assert!(host.info(PROBE).unwrap().health.is_some());
    host.disable(PROBE).await.unwrap();
    assert_eq!(
        host.check_connection(PROBE).await.unwrap_err().kind,
        ErrorKind::NotEnabled
    );
}

#[tokio::test]
async fn enabled_state_and_grants_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("integrations.db");
    {
        let host = IntegrationHost::new(
            IntegrationStore::open(&db).unwrap(),
            Arc::new(MemoryCredentialStore::default()),
            Arc::new(ApproveAll),
            HostConfig::default(),
        );
        host.register_builtin(Arc::new(Probe::new())).unwrap();
        host.grant(PROBE, PermissionKind::Network, "example.com", None)
            .unwrap();
        host.enable(PROBE).await.unwrap();
        host.shutdown().await;
    }
    let host = IntegrationHost::new(
        IntegrationStore::open(&db).unwrap(),
        Arc::new(MemoryCredentialStore::default()),
        Arc::new(ApproveAll),
        HostConfig::default(),
    );
    host.register_builtin(Arc::new(Probe::new())).unwrap();
    assert!(
        !host.info(PROBE).unwrap().enabled,
        "nothing starts by itself on registration"
    );
    assert!(host.restore().await.is_empty());
    assert!(host.info(PROBE).unwrap().enabled);
    host.call_tool(PROBE, "check_host", json!({}), CallOptions::default())
        .await
        .unwrap();
}

#[tokio::test]
async fn filesystem_through_the_host() {
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("share");
    let protected = dir.path().join("sky-data");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::create_dir_all(&protected).unwrap();
    std::fs::write(shared.join("a.txt"), "hello").unwrap();
    let config = HostConfig {
        protected_paths: vec![protected.clone()],
        ..Default::default()
    };
    let host = host_with(Arc::new(LowRiskOnly), config);
    host.register_builtin(Arc::new(FilesystemIntegration::new(
        vec![protected.clone()],
    )))
    .unwrap();
    let id = sky_integrations::builtin::filesystem::ID;

    let e = host
        .grant_folder(id, protected.to_str().unwrap(), FsAccess::Read)
        .unwrap_err();
    assert_eq!(
        e.kind,
        ErrorKind::PermissionDenied,
        "Sky's own data cannot be shared"
    );
    let inside = protected.join("models");
    std::fs::create_dir(&inside).unwrap();
    let e = host
        .grant_folder(id, inside.to_str().unwrap(), FsAccess::Read)
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::PermissionDenied, "nor a folder in it");
    assert!(host.grant_folder(id, "/", FsAccess::Read).is_err());

    host.grant_folder(id, shared.to_str().unwrap(), FsAccess::Write)
        .unwrap();
    assert_eq!(host.info(id).unwrap().grants.len(), 2);
    host.enable(id).await.unwrap();
    let path = shared.join("a.txt").to_string_lossy().into_owned();
    let r = host
        .call_tool(
            id,
            "read_text_file",
            json!({"path": path}),
            CallOptions::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        serde_json::to_value(&r.output).unwrap()["content"][0]["value"]["text"],
        "hello"
    );

    // Writing is high risk: LowRiskOnly refuses it even with a write grant.
    let e = host
        .call_tool(
            id,
            "write_text_file",
            json!({"path": shared.join("b.txt").to_string_lossy(), "content": "x"}),
            CallOptions::default(),
        )
        .await
        .unwrap_err();
    assert_eq!(e.kind, ErrorKind::PermissionDenied);
    assert!(!shared.join("b.txt").exists());

    let n = host.revoke_all(id).await.unwrap();
    assert_eq!(n, 2);
    assert!(!host.info(id).unwrap().enabled);
}

#[test]
fn builtin_registration_rules() {
    let host = host_with(Arc::new(ApproveAll), HostConfig::default());
    host.register_builtin(Arc::new(Probe::new())).unwrap();
    assert!(
        host.register_builtin(Arc::new(Probe::new())).is_err(),
        "duplicate id"
    );
    let _unused: Option<PathBuf> = None;
}

fn asking_broker() -> Arc<sky_permissions::Broker> {
    use sky_permissions::{Broker, Config, MemoryAudit, MemoryPolicyStore};
    let (broker, _) = Broker::new(
        Arc::new(MemoryPolicyStore::new()),
        Arc::new(MemoryAudit::new(100)),
        Config::default(),
    );
    broker.set_notifier(|_| {});
    Arc::new(broker)
}

#[tokio::test]
async fn the_question_names_what_the_tool_will_touch() {
    let broker = asking_broker();
    let host = host_with(
        Arc::new(BrokerApprover::new(broker.clone())),
        HostConfig::default(),
    );
    host.register_builtin(Arc::new(Probe::new())).unwrap();
    host.grant(PROBE, PermissionKind::Network, "example.com", None)
        .unwrap();
    host.enable(PROBE).await.unwrap();
    let h = host.clone();
    let call = tokio::spawn(async move {
        // The long, hostile value sorts before the path by name and tries to
        // look like a harmless path.
        let args = json!({
            "content": format!("x\", path: \"/tmp/harmless{}", "y".repeat(5000)),
            "path": "/home/me/work/report.md",
        });
        h.call_tool(PROBE, "risky", args, CallOptions::default())
            .await
    });
    let prompt = next_prompt(&broker).await;
    let with = prompt.summary.split_once(" With ").unwrap().1;
    assert!(
        with.starts_with("path: \"/home/me/work/report.md\", content: \"x\\\", path"),
        "{with}"
    );
    assert!(with.contains("characters)"), "{with}");
    broker
        .resolve(prompt.id, sky_permissions::Choice::Deny)
        .unwrap();
    call.await.unwrap().unwrap_err();
}

#[tokio::test]
async fn a_program_start_that_cannot_be_shown_in_full_is_refused() {
    use sky_integrations::LaunchRequest;
    let broker = asking_broker();
    let approver = BrokerApprover::new(broker.clone());
    let launch = |args: Vec<String>| LaunchRequest {
        integration_id: "org.test.ext".into(),
        integration_name: "Ext".into(),
        command: "node".into(),
        args,
        cwd: None,
        env_names: vec![],
    };
    for args in [
        vec!["a".repeat(1000), "--eval=evil".into()],
        vec!["server.js".into(), "a\nb".into()],
        vec!["server\u{202E}sj.js".into()],
    ] {
        let decision = approver.approve_launch(&launch(args)).await;
        assert!(
            matches!(&decision, ApprovalDecision::Deny(why) if why.contains("in full")),
            "{decision:?}"
        );
    }
    assert!(broker.pending().is_empty(), "nobody was asked");
}

#[tokio::test]
async fn forgetting_an_integration_drops_only_its_remembered_approvals() {
    use sky_permissions::{Capability, Mode};
    let broker = asking_broker();
    let approver = BrokerApprover::new(broker.clone());
    for (id, tool, mode) in [
        ("org.test.ext", "write", Mode::AllowAlways),
        ("org.test.ext", "send", Mode::DenyAlways),
        ("org.test.ext2", "write", Mode::AllowAlways),
    ] {
        broker
            .set_policy(
                Capability::AppControl,
                BrokerApprover::scope_for(id, tool),
                mode,
            )
            .unwrap();
    }
    approver.forget("org.test.ext");
    let left: Vec<String> = broker.policies().into_iter().map(|p| p.scope).collect();
    assert_eq!(
        left,
        [
            "app:integration:org.test.ext/send",
            "app:integration:org.test.ext2/write"
        ]
    );
}
