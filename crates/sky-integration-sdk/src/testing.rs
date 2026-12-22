//! Helpers for unit-testing integrations without a host.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio_util::sync::CancellationToken;

use crate::context::{CredentialAccess, IntegrationContext, PermissionView};
use crate::error::IntegrationError;
use crate::permission::FsAccess;
use crate::secret::Secret;

/// Fixed grants for tests.
#[derive(Debug, Clone, Default)]
pub struct StaticPermissions {
    pub read_folders: Vec<PathBuf>,
    pub write_folders: Vec<PathBuf>,
    pub hosts: Vec<String>,
    pub processes: Vec<String>,
}

impl PermissionView for StaticPermissions {
    fn folders(&self, access: FsAccess) -> Vec<PathBuf> {
        match access {
            FsAccess::Read => self.read_folders.clone(),
            FsAccess::Write => self.write_folders.clone(),
        }
    }
    fn allows_host(&self, host: &str) -> bool {
        self.hosts.iter().any(|h| h == host)
    }
    fn allows_process(&self, command: &str) -> bool {
        self.processes.iter().any(|p| p == command)
    }
}

/// In-memory credentials for tests.
#[derive(Debug, Clone, Default)]
pub struct MemoryCredentials(pub HashMap<String, String>);

impl CredentialAccess for MemoryCredentials {
    fn get(&self, slot: &str) -> Result<Option<Secret>, IntegrationError> {
        Ok(self.0.get(slot).map(|v| Secret::new(v.clone())))
    }
}

/// Builds a context with a 30 s timeout and a fresh cancellation token.
pub fn test_context<const N: usize>(
    integration_id: &str,
    permissions: StaticPermissions,
    credentials: [(&str, &str); N],
) -> IntegrationContext {
    let creds = MemoryCredentials(
        credentials
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect(),
    );
    IntegrationContext::new(
        integration_id,
        CancellationToken::new(),
        Duration::from_secs(30),
        Arc::new(permissions),
        Arc::new(creds),
    )
}
