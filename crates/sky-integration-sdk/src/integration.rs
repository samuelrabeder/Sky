use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::context::IntegrationContext;
use crate::error::IntegrationError;
use crate::manifest::Manifest;
use crate::permission::PermissionKind;

/// Risk of a tool call. The host's approver decides per risk level; model
/// output and tool results can never lower it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Risk {
    /// Reads data inside scopes the user already granted.
    Low,
    /// Effects are unknown to Sky (for example a third-party MCP tool) or
    /// data leaves the machine.
    Medium,
    /// Changes or deletes user data, or acts on the user's behalf remotely.
    High,
}

/// Description of one tool an integration offers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSpec {
    /// `[A-Za-z0-9_.-]{1,64}`, unique within the integration.
    pub name: String,
    pub description: String,
    /// JSON Schema of the arguments object.
    pub input_schema: Value,
    pub risk: Risk,
    /// True if the tool never changes anything. Informational for built-in
    /// tools; never trusted for third-party tools.
    pub read_only: bool,
    /// Permission kinds that must have at least one grant before the host
    /// dispatches the call. Scoped checks happen inside the call.
    pub requires: Vec<PermissionKind>,
    /// Overrides the manifest's default timeout.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// Validates a tool name.
pub fn validate_tool_name(name: &str) -> Result<(), String> {
    let ok = (1..=64).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'));
    if ok {
        Ok(())
    } else {
        Err(format!(
            "tool name `{name}` must be 1-64 characters of A-Z, a-z, 0-9, _, - and ."
        ))
    }
}

/// A piece of tool output. All output is untrusted data for the model.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Content {
    Text { text: String },
    Json { value: Value },
}

/// Result of a successful dispatch. `is_error` marks a tool-level failure
/// reported by the tool itself (for example "file not found" from a remote
/// MCP tool), as opposed to an [`IntegrationError`] raised by the
/// integration or host.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolOutput {
    pub content: Vec<Content>,
    #[serde(default)]
    pub is_error: bool,
}

impl ToolOutput {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            content: vec![Content::Text { text: text.into() }],
            is_error: false,
        }
    }

    pub fn json(value: Value) -> Self {
        Self {
            content: vec![Content::Json { value }],
            is_error: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionStatus {
    /// Reachable and authorised.
    Connected,
    /// Reachable, but credentials are missing or rejected.
    NeedsAuth,
    /// Reachable with reduced function (for example rate limited).
    Degraded,
    /// Not reachable.
    Unreachable,
}

/// Outcome of a connection check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionReport {
    pub status: ConnectionStatus,
    /// One line for the user; never contains secrets.
    pub detail: String,
    /// Version reported by the remote side, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_version: Option<String>,
}

impl ConnectionReport {
    pub fn new(status: ConnectionStatus, detail: impl Into<String>) -> Self {
        Self {
            status,
            detail: detail.into(),
            remote_version: None,
        }
    }
}

/// An integration. Implementations hold configuration only; every
/// capability (grants, secrets, cancellation, logging) arrives through the
/// [`IntegrationContext`] of each call.
///
/// The host guarantees:
/// - `call_tool` is only invoked while the integration is enabled, for a tool
///   returned by [`Integration::tools`], after the coarse permission check
///   and the approver accepted the call;
/// - the call is cancelled when its time limit passes, the user cancels, the
///   integration is disabled or a grant is revoked;
/// - panics are contained and reported as `Internal` errors.
#[async_trait]
pub trait Integration: Send + Sync + 'static {
    /// The manifest. Must stay the same for the lifetime of the value.
    fn manifest(&self) -> &Manifest;

    /// Tools currently offered.
    fn tools(&self) -> Vec<ToolSpec>;

    /// Called when the user enables the integration. Start processes or
    /// warm caches here. The default does nothing.
    async fn start(&self, _ctx: &IntegrationContext) -> Result<(), IntegrationError> {
        Ok(())
    }

    /// Called when the integration is disabled or the host shuts down.
    /// Must release processes and connections.
    async fn stop(&self) {}

    /// Re-reads a dynamic tool list (for example after an MCP
    /// `tools/list_changed` notification). The default does nothing.
    async fn refresh_tools(&self, _ctx: &IntegrationContext) -> Result<(), IntegrationError> {
        Ok(())
    }

    /// Checks reachability and authorisation without side effects.
    async fn check_connection(
        &self,
        ctx: &IntegrationContext,
    ) -> Result<ConnectionReport, IntegrationError>;

    /// Runs one tool. `args` is the JSON object the caller supplied; validate
    /// it (deserialize into a typed struct) before use.
    async fn call_tool(
        &self,
        ctx: &IntegrationContext,
        tool: &str,
        args: Value,
    ) -> Result<ToolOutput, IntegrationError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names() {
        assert!(validate_tool_name("read_text_file").is_ok());
        assert!(validate_tool_name("get-weather.v2").is_ok());
        assert!(validate_tool_name("").is_err());
        assert!(validate_tool_name("has space").is_err());
        assert!(validate_tool_name(&"a".repeat(65)).is_err());
    }

    #[test]
    fn content_serialization() {
        let out = ToolOutput::text("hi");
        let v = serde_json::to_value(&out).unwrap();
        assert_eq!(v["content"][0]["type"], "text");
        assert_eq!(v["isError"], false);
    }
}
