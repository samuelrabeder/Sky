//! Connects to a local MCP server through the integration host, lists its
//! tools and optionally calls one. Useful while developing an extension.
//!
//! ```sh
//! cargo run -p sky-integrations --example mcp_probe -- \
//!     [--call TOOL --args '{"k":"v"}'] -- COMMAND [ARGS...]
//! ```
//!
//! The example approves every call; the real app asks the user.

use std::sync::Arc;

use async_trait::async_trait;
use sky_integration_sdk::PermissionKind;
use sky_integrations::builtin::mcp::{extension_factory, LocalServerConfig};
use sky_integrations::{
    ApprovalDecision, ApprovalRequest, Approver, AuditQuery, CallOptions, HostConfig,
    IntegrationHost, IntegrationStore, LaunchRequest, MemoryCredentialStore,
};

struct ApproveForProbe;

#[async_trait]
impl Approver for ApproveForProbe {
    async fn approve(&self, r: &ApprovalRequest) -> ApprovalDecision {
        eprintln!(
            "approve: {} / {} (risk {:?})",
            r.integration_name, r.tool, r.risk
        );
        ApprovalDecision::Approve
    }

    /// The probe is run by hand by the person who typed the command.
    async fn approve_launch(&self, r: &LaunchRequest) -> ApprovalDecision {
        eprintln!("launch: {}", r.command_line());
        ApprovalDecision::Approve
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let split = args
        .iter()
        .position(|a| a == "--")
        .ok_or("usage: mcp_probe [--call TOOL --args JSON] -- COMMAND [ARGS...]")?;
    let (opts, server) = (&args[..split], &args[split + 1..]);
    let command = server.first().ok_or("missing COMMAND")?.clone();
    let mut call: Option<(String, serde_json::Value)> = None;
    let mut i = 0;
    while i < opts.len() {
        match opts[i].as_str() {
            "--call" => {
                let tool = opts.get(i + 1).ok_or("--call needs a tool")?.clone();
                call = Some((tool, serde_json::json!({})));
                i += 2;
            }
            "--args" => {
                let json = serde_json::from_str(opts.get(i + 1).ok_or("--args needs JSON")?)?;
                call.as_mut().ok_or("--args must follow --call")?.1 = json;
                i += 2;
            }
            other => return Err(format!("unknown option {other}").into()),
        }
    }

    let host = IntegrationHost::with_extension_factory(
        IntegrationStore::open_in_memory()?,
        Arc::new(MemoryCredentialStore::default()),
        Arc::new(ApproveForProbe),
        HostConfig::default(),
        extension_factory(),
    );
    let manifest = LocalServerConfig {
        id: "dev.probe.server".into(),
        name: "Probe".into(),
        description: "Server under test".into(),
        command: command.clone(),
        args: server[1..].to_vec(),
        env: Default::default(),
        cwd: None,
        timeout_ms: Some(60_000),
    }
    .into_manifest();
    let id = host.install_extension(manifest).await?.id;
    host.grant(&id, PermissionKind::Process, &command, None)?;
    host.enable(&id).await?;
    let health = host.check_connection(&id).await?;
    println!(
        "connection: {:?} - {}",
        health.report.status, health.report.detail
    );
    for tool in host.list_tools(&id).await? {
        let first_line = tool.description.lines().next().unwrap_or_default();
        println!("tool: {} - {}", tool.name, first_line);
    }
    if let Some((tool, args)) = call {
        let result = host
            .call_tool(&id, &tool, args, CallOptions::default())
            .await?;
        println!("{}", serde_json::to_string_pretty(&result.output)?);
    }
    for entry in host.audit_log(&AuditQuery::default())?.iter().rev() {
        println!("log: {:?} {} {}", entry.event, entry.outcome, entry.detail);
    }
    host.shutdown().await;
    Ok(())
}
