//! Integration host runtime for Sky.
//!
//! [`IntegrationHost`] owns every integration's lifecycle and is the only
//! path to its tools. A call goes through these steps, in order:
//!
//! 1. the integration exists and is enabled;
//! 2. the tool exists and the arguments are a JSON object;
//! 3. every permission kind the tool requires has an active grant;
//! 4. the [`Approver`] accepts the call (risk is at least `Medium` for
//!    third-party extensions, whatever they declare);
//! 5. a concurrency slot is free;
//! 6. the call runs in its own task with a time limit and a cancellation
//!    token that fires on timeout, user cancel, disable or revocation;
//! 7. secrets handed out during the call are scrubbed from the result, the
//!    result is size-limited and marked untrusted, and one activity-log
//!    entry is written.
//!
//! Built-in reference integrations live in [`builtin`].

pub mod approver;
pub mod builtin;
pub mod credentials;
mod host;
pub mod store;

pub use approver::{
    preview_arguments, ApprovalDecision, ApprovalRequest, Approver, BrokerApprover, LaunchRequest,
    LowRiskOnly, Recheck,
};
#[cfg(feature = "os-keyring")]
pub use credentials::KeyringCredentialStore;
pub use credentials::{CredentialStore, MemoryCredentialStore};
pub use host::{
    CallOptions, CredentialInfo, ExtensionFactory, HealthRecord, HostConfig, InstallOutcome,
    IntegrationHost, IntegrationInfo, ToolResult,
};
pub use store::{AuditEntry, AuditEvent, AuditQuery, Grant, IntegrationStore, StoreError};
