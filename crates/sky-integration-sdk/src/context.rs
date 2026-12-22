use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::error::IntegrationError;
use crate::permission::FsAccess;
use crate::secret::Secret;

/// Read-only view of the grants the user gave this integration. The host
/// answers from its live grant table, so a revocation takes effect on the
/// next check, also inside a running call.
pub trait PermissionView: Send + Sync {
    /// Canonical folder roots granted for `access`.
    fn folders(&self, access: FsAccess) -> Vec<PathBuf>;
    /// Exact host match (lower-case, without port).
    fn allows_host(&self, host: &str) -> bool;
    /// Exact command match.
    fn allows_process(&self, command: &str) -> bool;
}

/// Access to this integration's credential slots. The host only returns
/// slots that the manifest declares; other extensions' slots are invisible.
pub trait CredentialAccess: Send + Sync {
    fn get(&self, slot: &str) -> Result<Option<Secret>, IntegrationError>;
}

const MAX_NOTES: usize = 32;
const MAX_NOTE_CHARS: usize = 300;

/// Everything an integration may use during a call or a connection check.
///
/// Integrations get capabilities only through this context: grants,
/// credentials, cancellation and the activity log. It is cheap to clone.
#[derive(Clone)]
pub struct IntegrationContext {
    integration_id: Arc<str>,
    cancel: CancellationToken,
    timeout: Duration,
    permissions: Arc<dyn PermissionView>,
    credentials: Arc<dyn CredentialAccess>,
    notes: Arc<Mutex<Vec<String>>>,
}

impl IntegrationContext {
    pub fn new(
        integration_id: &str,
        cancel: CancellationToken,
        timeout: Duration,
        permissions: Arc<dyn PermissionView>,
        credentials: Arc<dyn CredentialAccess>,
    ) -> Self {
        Self {
            integration_id: Arc::from(integration_id),
            cancel,
            timeout,
            permissions,
            credentials,
            notes: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn integration_id(&self) -> &str {
        &self.integration_id
    }

    /// Cancelled when the user stops the call, disables the integration or
    /// revokes a permission. Long operations should check it between steps.
    pub fn cancel_token(&self) -> &CancellationToken {
        &self.cancel
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    /// Returns `Err(Cancelled)` if the call was cancelled.
    pub fn check_cancelled(&self) -> Result<(), IntegrationError> {
        if self.cancel.is_cancelled() {
            Err(IntegrationError::cancelled())
        } else {
            Ok(())
        }
    }

    /// Time limit of the current call, enforced by the host.
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    pub fn permissions(&self) -> &dyn PermissionView {
        self.permissions.as_ref()
    }

    /// Fails with `PermissionDenied` unless the user granted `network` for
    /// exactly this host.
    pub fn require_host(&self, host: &str) -> Result<(), IntegrationError> {
        let host = host.to_ascii_lowercase();
        if self.permissions.allows_host(&host) {
            Ok(())
        } else {
            Err(IntegrationError::permission_denied(format!(
                "network access to {host} is not granted"
            )))
        }
    }

    /// Reads a credential slot declared in the manifest.
    pub fn secret(&self, slot: &str) -> Result<Option<Secret>, IntegrationError> {
        self.credentials.get(slot)
    }

    /// Records what the call touched (a path, a repository, a remote tool)
    /// for the user-visible activity log. Never pass contents or secrets.
    pub fn note(&self, target: impl Into<String>) {
        let mut target: String = target.into();
        target.retain(|c| !c.is_control());
        if target.chars().count() > MAX_NOTE_CHARS {
            target = target.chars().take(MAX_NOTE_CHARS).collect::<String>() + "…";
        }
        if let Ok(mut notes) = self.notes.lock() {
            if notes.len() < MAX_NOTES {
                notes.push(target);
            }
        }
    }

    /// Notes recorded so far (used by the host after a call).
    pub fn take_notes(&self) -> Vec<String> {
        self.notes
            .lock()
            .map(|mut n| std::mem::take(&mut *n))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use crate::testing::{test_context, StaticPermissions};

    #[test]
    fn notes_are_sanitised_and_capped() {
        let ctx = test_context("org.example.t", StaticPermissions::default(), []);
        ctx.note("a\nb");
        ctx.note("x".repeat(500));
        for _ in 0..40 {
            ctx.note("n");
        }
        let notes = ctx.take_notes();
        assert_eq!(notes[0], "ab");
        assert!(notes[1].ends_with('…'));
        assert_eq!(notes.len(), 32);
        assert!(ctx.take_notes().is_empty());
    }

    #[test]
    fn host_check_is_case_insensitive() {
        let perms = StaticPermissions {
            hosts: vec!["api.github.com".into()],
            ..Default::default()
        };
        let ctx = test_context("org.example.t", perms, []);
        assert!(ctx.require_host("API.github.com").is_ok());
        assert!(ctx.require_host("evil.example").is_err());
    }
}
