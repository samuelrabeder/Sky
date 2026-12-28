//! Permissions and defensive checks for Sky.
//!
//! - [`broker`]: the permission broker with once / session / always / ask /
//!   deny decisions, revocation, an audit log and the emergency stop.
//! - [`paths`]: resolving file paths inside allowed roots, refusing
//!   credential stores and other sensitive locations.
//! - [`network`]: classifying outbound hosts (loopback, private, link-local,
//!   cloud metadata) so callers can refuse dangerous targets.
//! - [`TaskGrant`]: what a task in a folder may do without a question.
//! - [`untrusted`]: the [`untrusted::Untrusted`] wrapper and taint tracking for
//!   screen, web and file content, framing before it reaches a model, and
//!   flagging common prompt-injection markers.
//! - [`screen`]: recognising windows whose content must not be captured.
//!
//! The crate has no UI, Tauri or database dependency; persistence is behind
//! [`PolicyStore`] and [`AuditSink`].

mod audit;
pub mod broker;
mod capability;
mod change;
pub mod network;
pub mod paths;
mod policy;
pub mod screen;
mod task;
mod text;
pub mod untrusted;

pub use audit::{AuditEntry, AuditSink, MemoryAudit, Reason};
pub use broker::{
    Authorization, Broker, BrokerError, Choice, Config, Denial, Evaluation, PendingPrompt,
    PolicyView, Request, MAX_SUMMARY_CHARS,
};
pub use capability::{Capability, Risk, Scope, ScopeError, UnknownCapability, MAX_SCOPE_LEN};
pub use change::{ChangeKind, FileChange, Hunk, Line, LineKind};
pub use policy::{MemoryPolicyStore, Mode, PolicyEntry, PolicyStore, StoreError};
pub use task::{Level, TaskGrant, MAX_TASKS};
pub use text::sanitize_display;

/// Test helper: `/a` is not absolute on Windows, so tests add a drive there.
#[cfg(test)]
pub(crate) fn abs(path: &str) -> std::path::PathBuf {
    if cfg!(windows) {
        format!("C:{path}").into()
    } else {
        path.into()
    }
}
