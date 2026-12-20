//! Stored permissions: what the user decided for a capability and scope.

use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::capability::{Capability, Scope};

/// What happens when a request matches an entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Mode {
    /// Allowed until Sky quits. Kept in memory only.
    AllowSession,
    /// Allowed until the user revokes it. Stored.
    AllowAlways,
    /// Always ask, even if a wider entry would allow it. Stored.
    AskAlways,
    /// Never allowed and never asked. Stored.
    DenyAlways,
}

impl Mode {
    /// Whether the mode is written to disk.
    pub const fn persistent(self) -> bool {
        !matches!(self, Mode::AllowSession)
    }

    /// Whether the mode lets requests through without asking.
    pub const fn allows(self) -> bool {
        matches!(self, Mode::AllowSession | Mode::AllowAlways)
    }

    /// Identifier used in the database.
    pub const fn id(self) -> &'static str {
        match self {
            Mode::AllowSession => "allow_session",
            Mode::AllowAlways => "allow_always",
            Mode::AskAlways => "ask_always",
            Mode::DenyAlways => "deny_always",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        [
            Mode::AllowSession,
            Mode::AllowAlways,
            Mode::AskAlways,
            Mode::DenyAlways,
        ]
        .into_iter()
        .find(|m| m.id() == id)
    }

    /// Tie-break between entries of equal specificity: refusing wins.
    pub(crate) const fn strictness(self) -> u8 {
        match self {
            Mode::DenyAlways => 3,
            Mode::AskAlways => 2,
            Mode::AllowSession | Mode::AllowAlways => 1,
        }
    }
}

/// One stored decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PolicyEntry {
    pub capability: Capability,
    pub scope: Scope,
    pub mode: Mode,
    /// Unix time in seconds when the decision was made.
    pub created_at: u64,
}

/// A store failure. The text is shown to the user, so it must not contain
/// request content.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct StoreError(pub String);

/// Persistence for the entries whose mode is [`Mode::persistent`].
pub trait PolicyStore: Send + Sync {
    /// Rows that cannot be understood are reported in the second element
    /// (and skipped), never silently dropped.
    fn load(&self) -> Result<(Vec<PolicyEntry>, Vec<String>), StoreError>;
    /// Inserts or replaces the entry for the capability and scope.
    fn save(&self, entry: &PolicyEntry) -> Result<(), StoreError>;
    /// Returns whether an entry existed.
    fn remove(&self, capability: Capability, scope: &Scope) -> Result<bool, StoreError>;
    /// Removes the entries of one capability; returns how many.
    fn remove_capability(&self, capability: Capability) -> Result<usize, StoreError>;
    /// Removes every entry; returns how many.
    fn clear(&self) -> Result<usize, StoreError>;
}

/// Store that keeps entries in memory. Used by tests and when no database is
/// available.
#[derive(Default)]
pub struct MemoryPolicyStore {
    entries: Mutex<Vec<PolicyEntry>>,
    fail_writes: std::sync::atomic::AtomicBool,
}

impl MemoryPolicyStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Makes every later write fail (for tests of the failure path).
    pub fn fail_writes(&self, fail: bool) {
        self.fail_writes
            .store(fail, std::sync::atomic::Ordering::Relaxed);
    }

    fn check(&self) -> Result<(), StoreError> {
        if self.fail_writes.load(std::sync::atomic::Ordering::Relaxed) {
            Err(StoreError("the permission store is not writable".into()))
        } else {
            Ok(())
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<PolicyEntry>> {
        self.entries.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl PolicyStore for MemoryPolicyStore {
    fn load(&self) -> Result<(Vec<PolicyEntry>, Vec<String>), StoreError> {
        Ok((self.lock().clone(), Vec::new()))
    }

    fn save(&self, entry: &PolicyEntry) -> Result<(), StoreError> {
        self.check()?;
        let mut entries = self.lock();
        entries.retain(|e| !(e.capability == entry.capability && e.scope == entry.scope));
        entries.push(entry.clone());
        Ok(())
    }

    fn remove(&self, capability: Capability, scope: &Scope) -> Result<bool, StoreError> {
        self.check()?;
        let mut entries = self.lock();
        let before = entries.len();
        entries.retain(|e| !(e.capability == capability && &e.scope == scope));
        Ok(entries.len() != before)
    }

    fn remove_capability(&self, capability: Capability) -> Result<usize, StoreError> {
        self.check()?;
        let mut entries = self.lock();
        let before = entries.len();
        entries.retain(|e| e.capability != capability);
        Ok(before - entries.len())
    }

    fn clear(&self) -> Result<usize, StoreError> {
        self.check()?;
        let mut entries = self.lock();
        let n = entries.len();
        entries.clear();
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_ids_round_trip() {
        for m in [
            Mode::AllowSession,
            Mode::AllowAlways,
            Mode::AskAlways,
            Mode::DenyAlways,
        ] {
            assert_eq!(Mode::from_id(m.id()), Some(m));
        }
        assert_eq!(Mode::from_id("allow"), None);
        assert!(!Mode::AllowSession.persistent());
        assert!(Mode::DenyAlways.persistent() && !Mode::DenyAlways.allows());
    }

    #[test]
    fn memory_store_replaces_by_key_and_removes() {
        let store = MemoryPolicyStore::new();
        let mut entry = PolicyEntry {
            capability: Capability::FileRead,
            scope: Scope::Path(crate::abs("/a")),
            mode: Mode::AllowAlways,
            created_at: 1,
        };
        store.save(&entry).unwrap();
        entry.mode = Mode::DenyAlways;
        store.save(&entry).unwrap();
        let (loaded, warnings) = store.load().unwrap();
        assert_eq!(loaded, [entry.clone()]);
        assert!(warnings.is_empty());
        assert!(store.remove(Capability::FileRead, &entry.scope).unwrap());
        assert!(!store.remove(Capability::FileRead, &entry.scope).unwrap());
        store.save(&entry).unwrap();
        assert_eq!(store.remove_capability(Capability::FileRead).unwrap(), 1);
        store.save(&entry).unwrap();
        assert_eq!(store.clear().unwrap(), 1);
    }
}
