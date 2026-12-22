//! Approval hook for tool calls.
//!
//! - [`BrokerApprover`] asks the central permission broker of
//!   `sky-permissions`, which applies remembered decisions, the emergency
//!   stop and the tainted-context rule, and prompts the user otherwise.
//! - [`LowRiskOnly`] runs low-risk calls inside granted scopes and refuses
//!   everything else; useful where no prompt UI exists (tests, headless).

use std::sync::Arc;

use async_trait::async_trait;
use serde::Serialize;
use sky_integration_sdk::{Entry, Manifest, Risk};
use sky_permissions::{Broker, Capability, Request, Scope};

/// What the approver sees. Argument *values* are not included: they may hold
/// file contents or personal data and are shown by the UI from the original
/// request if needed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApprovalRequest {
    pub integration_id: String,
    pub integration_name: String,
    pub tool: String,
    pub tool_description: String,
    pub risk: Risk,
    pub read_only: bool,
    pub third_party: bool,
    pub tainted: bool,
    pub argument_keys: Vec<String>,
}

/// What starting an extension's local program means, for the approval dialog
/// and the permission broker. Starting an MCP stdio server is code execution
/// on the user's computer, so the exact command, its arguments and the
/// working folder are shown and approved, not just the program name. Values
/// of environment variables are never included (they may be secrets).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchRequest {
    pub integration_id: String,
    pub integration_name: String,
    pub command: String,
    pub args: Vec<String>,
    /// `None`: the program starts in an empty private temporary folder.
    pub cwd: Option<String>,
    /// Names of the environment variables set for the program.
    pub env_names: Vec<String>,
}

impl LaunchRequest {
    /// `None` for manifests that do not start a local program.
    pub fn from_manifest(manifest: &Manifest) -> Option<Self> {
        let Entry::McpStdio {
            command,
            args,
            env,
            credential_env,
            cwd,
        } = &manifest.entry
        else {
            return None;
        };
        let mut env_names: Vec<String> = env.keys().chain(credential_env.keys()).cloned().collect();
        env_names.sort();
        env_names.dedup();
        Some(Self {
            integration_id: manifest.id.clone(),
            integration_name: manifest.name.clone(),
            command: command.clone(),
            args: args.clone(),
            cwd: cwd.clone(),
            env_names,
        })
    }

    /// The command line as shown to the user: arguments with spaces or
    /// quotes are wrapped in double quotes so that the boundaries are clear.
    pub fn command_line(&self) -> String {
        std::iter::once(self.command.as_str())
            .chain(self.args.iter().map(String::as_str))
            .map(quote)
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn quote(part: &str) -> String {
    if part.is_empty() || part.chars().any(|c| c.is_whitespace() || c == '"') {
        format!("\"{}\"", part.replace('"', "\\\""))
    } else {
        part.to_owned()
    }
}

/// A check the host runs right before the tool starts. It fails when the
/// approval has become invalid in the meantime (emergency stop, revoked
/// permission, approval too old).
#[derive(Clone)]
pub struct Recheck(Arc<dyn Fn() -> Result<(), String> + Send + Sync>);

impl Recheck {
    pub fn new(check: impl Fn() -> Result<(), String> + Send + Sync + 'static) -> Self {
        Self(Arc::new(check))
    }

    /// `Err` carries the reason shown to the user.
    pub fn run(&self) -> Result<(), String> {
        (self.0)()
    }
}

impl std::fmt::Debug for Recheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Recheck")
    }
}

impl PartialEq for Recheck {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Recheck {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalDecision {
    Approve,
    /// Approved, but the host must run the [`Recheck`] immediately before the
    /// tool starts and refuse the call if it fails.
    ApproveChecked(Recheck),
    Deny(String),
}

#[async_trait]
pub trait Approver: Send + Sync {
    async fn approve(&self, request: &ApprovalRequest) -> ApprovalDecision;

    /// Asked every time the host starts an extension's local program. The
    /// default refuses: an approver that cannot show the command to the
    /// user must not let it run.
    async fn approve_launch(&self, request: &LaunchRequest) -> ApprovalDecision {
        ApprovalDecision::Deny(format!(
            "{} wants to start a program on this computer, and no approval prompt is available yet",
            request.integration_name
        ))
    }
}

/// Approves `Risk::Low`, denies everything else.
#[derive(Debug, Default, Clone, Copy)]
pub struct LowRiskOnly;

#[async_trait]
impl Approver for LowRiskOnly {
    async fn approve(&self, request: &ApprovalRequest) -> ApprovalDecision {
        if request.risk == Risk::Low {
            ApprovalDecision::Approve
        } else {
            ApprovalDecision::Deny(format!(
                "{} needs approval for {:?}-risk tools, and no approval prompt is available yet",
                request.integration_name, request.risk
            ))
        }
    }
}

/// Routes every call above `Risk::Low` through the permission broker.
///
/// Mapping (until the broker gains a dedicated integration capability):
/// capability `app.control`, scope `App("integration:<id>/<tool>")`. That
/// capability is `High` risk in the broker, so a call is asked about unless
/// the user chose "always" for exactly this tool, and a tainted call can
/// never use a remembered approval. Low-risk built-in tools run inside the
/// grants the user already gave and are not asked about again.
pub struct BrokerApprover {
    broker: Arc<Broker>,
}

impl BrokerApprover {
    pub fn new(broker: Arc<Broker>) -> Self {
        Self { broker }
    }

    pub fn scope_for(integration_id: &str, tool: &str) -> Scope {
        Scope::App(format!("integration:{integration_id}/{tool}"))
    }
}

#[async_trait]
impl Approver for BrokerApprover {
    async fn approve(&self, request: &ApprovalRequest) -> ApprovalDecision {
        if self.broker.is_stopped() {
            return ApprovalDecision::Deny("the emergency stop is active".into());
        }
        if request.risk == Risk::Low && !request.third_party {
            return ApprovalDecision::Approve;
        }
        let summary = format!(
            "{} wants to run its tool \"{}\"{}.",
            request.integration_name,
            request.tool,
            if request.third_party {
                " (third-party extension; Sky cannot see what it does)"
            } else {
                ""
            }
        );
        let broker_request = Request::new(
            Capability::AppControl,
            Self::scope_for(&request.integration_id, &request.tool),
        )
        .source("integrations")
        .tainted(request.tainted)
        .summary(&summary);
        self.decide(broker_request).await
    }

    /// Starting a local program is `shell.execute`, which the broker always
    /// asks about (it cannot be remembered). The exact command line, folder
    /// and variable names are in the question.
    async fn approve_launch(&self, request: &LaunchRequest) -> ApprovalDecision {
        if self.broker.is_stopped() {
            return ApprovalDecision::Deny("the emergency stop is active".into());
        }
        let folder = request
            .cwd
            .as_deref()
            .unwrap_or("an empty private temporary folder");
        let env = if request.env_names.is_empty() {
            String::new()
        } else {
            format!(" Environment variables: {}.", request.env_names.join(", "))
        };
        let summary = format!(
            "{} wants to start this program on your computer: {} (folder: {folder}).{env}",
            request.integration_name,
            request.command_line(),
        );
        let broker_request = Request::new(
            Capability::ShellExecute,
            Scope::Other(request.command_line()),
        )
        .source("integrations")
        .summary(&summary);
        self.decide(broker_request).await
    }
}

impl BrokerApprover {
    async fn decide(&self, broker_request: Request) -> ApprovalDecision {
        match self.broker.authorize(broker_request).await {
            // Keep the proof: the user may press the emergency stop, or revoke
            // the permission, while the host waits for a free call slot.
            Ok(authorization) => {
                let broker = self.broker.clone();
                ApprovalDecision::ApproveChecked(Recheck::new(move || {
                    authorization
                        .verify(&broker)
                        .map_err(|denial| denial.to_string())
                }))
            }
            Err(denial) => ApprovalDecision::Deny(denial.to_string()),
        }
    }
}
