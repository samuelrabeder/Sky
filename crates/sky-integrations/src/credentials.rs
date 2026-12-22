//! Storage of integration credentials.
//!
//! Secrets live in the OS credential store in production
//! ([`KeyringCredentialStore`], feature `os-keyring`). They are never written
//! to SQLite, files, logs or IPC responses.

use std::collections::HashMap;
use std::sync::Mutex;

use sky_integration_sdk::Secret;

pub trait CredentialStore: Send + Sync {
    fn get(&self, integration_id: &str, slot: &str) -> Result<Option<Secret>, String>;
    fn set(&self, integration_id: &str, slot: &str, value: &Secret) -> Result<(), String>;
    /// Deleting a missing entry is not an error.
    fn delete(&self, integration_id: &str, slot: &str) -> Result<(), String>;
}

/// Account name used in the OS credential store.
pub fn account_name(integration_id: &str, slot: &str) -> String {
    format!("integration/{integration_id}/{slot}")
}

/// Process-local store for tests and for platforms without a credential
/// store in development. Never use it as a silent fallback in production.
#[derive(Default)]
pub struct MemoryCredentialStore {
    values: Mutex<HashMap<String, String>>,
}

impl CredentialStore for MemoryCredentialStore {
    fn get(&self, integration_id: &str, slot: &str) -> Result<Option<Secret>, String> {
        let values = self
            .values
            .lock()
            .map_err(|_| "credential store poisoned")?;
        Ok(values
            .get(&account_name(integration_id, slot))
            .map(|v| Secret::new(v.clone())))
    }

    fn set(&self, integration_id: &str, slot: &str, value: &Secret) -> Result<(), String> {
        let mut values = self
            .values
            .lock()
            .map_err(|_| "credential store poisoned")?;
        values.insert(
            account_name(integration_id, slot),
            value.expose().to_owned(),
        );
        Ok(())
    }

    fn delete(&self, integration_id: &str, slot: &str) -> Result<(), String> {
        let mut values = self
            .values
            .lock()
            .map_err(|_| "credential store poisoned")?;
        values.remove(&account_name(integration_id, slot));
        Ok(())
    }
}

/// OS credential store (macOS Keychain, Windows Credential Manager, Linux
/// Secret Service). There is deliberately no plaintext fallback: if the
/// store is unavailable, saving fails and the user is told why.
#[cfg(feature = "os-keyring")]
pub struct KeyringCredentialStore {
    service: String,
}

#[cfg(feature = "os-keyring")]
impl KeyringCredentialStore {
    /// `service` should be the app's credential service name, so integration
    /// secrets sit next to provider keys in the same keychain item group.
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    fn entry(&self, integration_id: &str, slot: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(&self.service, &account_name(integration_id, slot))
            .map_err(|e| format!("credential store unavailable: {e}"))
    }
}

#[cfg(feature = "os-keyring")]
impl CredentialStore for KeyringCredentialStore {
    fn get(&self, integration_id: &str, slot: &str) -> Result<Option<Secret>, String> {
        match self.entry(integration_id, slot)?.get_password() {
            Ok(v) => Ok(Some(Secret::new(v))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(format!("cannot read credential: {e}")),
        }
    }

    fn set(&self, integration_id: &str, slot: &str, value: &Secret) -> Result<(), String> {
        self.entry(integration_id, slot)?
            .set_password(value.expose())
            .map_err(|e| format!("cannot save credential: {e}"))
    }

    fn delete(&self, integration_id: &str, slot: &str) -> Result<(), String> {
        match self.entry(integration_id, slot)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(format!("cannot delete credential: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_store_is_scoped_per_integration() {
        let s = MemoryCredentialStore::default();
        s.set("a.b", "token", &Secret::new("one")).unwrap();
        assert_eq!(s.get("a.b", "token").unwrap().unwrap().expose(), "one");
        assert!(s.get("c.d", "token").unwrap().is_none());
        s.delete("a.b", "token").unwrap();
        s.delete("a.b", "token").unwrap();
        assert!(s.get("a.b", "token").unwrap().is_none());
    }
}
