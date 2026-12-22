//! Sky integration SDK.
//!
//! This crate is the stable surface for everyone who writes an integration
//! for Sky: the [`Integration`] trait, the extension [`Manifest`], the
//! [`permission`] model, the error type and test helpers. It contains no host
//! logic; the host runtime lives in `sky-integrations`.
//!
//! See `docs/integrations/` in the repository for the developer guide.

mod context;
mod error;
mod integration;
pub mod manifest;
pub mod permission;
mod secret;
pub mod testing;
mod version;

pub use context::{CredentialAccess, IntegrationContext, PermissionView};
pub use error::{ErrorKind, IntegrationError};
pub use integration::{
    validate_tool_name, ConnectionReport, ConnectionStatus, Content, Integration, Risk, ToolOutput,
    ToolSpec,
};
pub use manifest::{CredentialSlot, Entry, Manifest, ManifestError, ManifestOrigin};
pub use permission::{FsAccess, PermissionKind, PermissionRequest};
pub use secret::Secret;
pub use version::{
    check_sdk_requirement, sdk_api_version, MANIFEST_SCHEMA_VERSION, SDK_API_VERSION,
};

/// Re-exported so integrations do not need their own `tokio-util` dependency.
pub use tokio_util::sync::CancellationToken;
