//! API keys in the operating system's credential store.
//!
//! Keys never touch Sky's own files. If no credential store is available,
//! saving fails and the user is told; there is no plain-text fallback.

#[cfg(test)]
use std::collections::HashMap;
#[cfg(test)]
use std::sync::Mutex;

/// Service name under which Sky's credentials are stored.
pub const SERVICE: &str = "dev.sky.desktop";

/// Where provider API keys live. Accounts are `provider:<id>`.
pub trait SecretStore: Send + Sync {
    fn get(&self, account: &str) -> Result<Option<String>, String>;
    fn set(&self, account: &str, secret: &str) -> Result<(), String>;
    /// Deleting a missing entry is not an error.
    fn delete(&self, account: &str) -> Result<(), String>;
}

pub fn account_for(provider_id: &str) -> String {
    format!("provider:{provider_id}")
}

/// macOS Keychain, Windows Credential Manager or the Secret Service on Linux.
pub struct KeyringStore;

impl KeyringStore {
    fn entry(account: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(SERVICE, account).map_err(describe)
    }
}

fn describe(err: keyring::Error) -> String {
    match err {
        keyring::Error::NoStorageAccess(_) | keyring::Error::PlatformFailure(_) => format!(
            "the system credential store is not available ({err}); \
             on Linux, a Secret Service such as GNOME Keyring or KWallet must be running"
        ),
        other => format!("credential store error: {other}"),
    }
}

impl SecretStore for KeyringStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        match Self::entry(account)?.get_password() {
            Ok(secret) => Ok(Some(secret)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(describe(e)),
        }
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        let entry = Self::entry(account)?;
        entry.set_password(secret).map_err(describe)?;
        // Some backends accept a write they cannot persist; read it back.
        match entry.get_password() {
            Ok(stored) if stored == secret => Ok(()),
            Ok(_) => Err("the credential store returned a different value after saving".into()),
            Err(e) => Err(describe(e)),
        }
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        match Self::entry(account)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(describe(e)),
        }
    }
}

/// In-memory store for tests.
#[cfg(test)]
#[derive(Default)]
pub struct MemoryStore {
    entries: Mutex<HashMap<String, String>>,
    fail: bool,
}

#[cfg(test)]
impl MemoryStore {
    /// A store whose every operation fails, like a missing Secret Service.
    pub fn unavailable() -> Self {
        Self {
            entries: Mutex::default(),
            fail: true,
        }
    }

    fn check(&self) -> Result<(), String> {
        if self.fail {
            Err("the system credential store is not available".into())
        } else {
            Ok(())
        }
    }

    fn entries(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
impl SecretStore for MemoryStore {
    fn get(&self, account: &str) -> Result<Option<String>, String> {
        self.check()?;
        Ok(self.entries().get(account).cloned())
    }

    fn set(&self, account: &str, secret: &str) -> Result<(), String> {
        self.check()?;
        self.entries().insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn delete(&self, account: &str) -> Result<(), String> {
        self.check()?;
        self.entries().remove(account);
        Ok(())
    }
}
