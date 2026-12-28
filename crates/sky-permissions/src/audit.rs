//! A local record of what was allowed or refused, without the content of
//! the request.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::capability::Capability;

/// Why a request was allowed or refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
pub enum Reason {
    #[error("allowed by a permanent permission")]
    GrantAlways,
    #[error("allowed by a permission for this session")]
    GrantSession,
    #[error("allowed once by the user")]
    UserOnce,
    #[error("allowed for this session by the user")]
    UserSession,
    #[error("allowed permanently by the user")]
    UserAlways,
    #[error("allowed for the task in this folder")]
    TaskGrant,
    #[error("the task only plans and changes nothing")]
    TaskPlan,
    #[error("blocked by a \"never allow\" permission")]
    PolicyDeny,
    #[error("refused by the user")]
    UserDenied,
    #[error("refused by the user; Sky will not ask again")]
    UserDeniedAlways,
    #[error("the emergency stop is active")]
    EmergencyStop,
    #[error("the question was not answered in time")]
    Timeout,
    #[error("too many questions are waiting for an answer")]
    TooManyPrompts,
    #[error("the request is malformed")]
    InvalidRequest,
    #[error("the question was withdrawn")]
    Cancelled,
    #[error("no way to ask the user is available")]
    NoPrompter,
}

impl Reason {
    /// Whether the request went ahead.
    pub const fn allowed(self) -> bool {
        matches!(
            self,
            Reason::GrantAlways
                | Reason::GrantSession
                | Reason::TaskGrant
                | Reason::UserOnce
                | Reason::UserSession
                | Reason::UserAlways
        )
    }
}

/// One decision. Holds the scope (a path, host or app) but never the
/// request's free-text summary, which may contain user data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    /// Unix time in milliseconds.
    pub at_ms: u64,
    pub capability: Capability,
    pub scope: String,
    /// Component that asked, for example `automation`.
    pub source: String,
    /// The request was made while untrusted content was in play.
    pub tainted: bool,
    pub allowed: bool,
    pub reason: Reason,
}

/// Where decisions are recorded. Implementations must not block for long and
/// must not fail the caller: auditing is best-effort.
pub trait AuditSink: Send + Sync {
    fn record(&self, entry: &AuditEntry);
    /// Newest first.
    fn recent(&self, limit: usize) -> Vec<AuditEntry>;
    /// Deletes the whole log.
    fn clear(&self);
}

/// Bounded in-memory log.
pub struct MemoryAudit {
    entries: Mutex<VecDeque<AuditEntry>>,
    capacity: usize,
}

impl MemoryAudit {
    pub fn new(capacity: usize) -> Self {
        Self {
            entries: Mutex::new(VecDeque::new()),
            capacity: capacity.max(1),
        }
    }
}

impl Default for MemoryAudit {
    fn default() -> Self {
        Self::new(1000)
    }
}

impl AuditSink for MemoryAudit {
    fn record(&self, entry: &AuditEntry) {
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        if entries.len() >= self.capacity {
            entries.pop_front();
        }
        entries.push_back(entry.clone());
    }

    fn recent(&self, limit: usize) -> Vec<AuditEntry> {
        let entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.iter().rev().take(limit).cloned().collect()
    }

    fn clear(&self) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: u64) -> AuditEntry {
        AuditEntry {
            at_ms: n,
            capability: Capability::FileRead,
            scope: "path:/x".into(),
            source: "test".into(),
            tainted: false,
            allowed: true,
            reason: Reason::UserOnce,
        }
    }

    #[test]
    fn memory_audit_keeps_the_newest_entries_first() {
        let audit = MemoryAudit::new(3);
        for n in 1..=5 {
            audit.record(&entry(n));
        }
        let recent: Vec<_> = audit.recent(10).iter().map(|e| e.at_ms).collect();
        assert_eq!(recent, [5, 4, 3]);
        assert_eq!(audit.recent(1).len(), 1);
        audit.clear();
        assert!(audit.recent(10).is_empty());
    }

    #[test]
    fn only_grants_and_user_approvals_count_as_allowed() {
        assert!(Reason::GrantAlways.allowed() && Reason::UserOnce.allowed());
        for r in [
            Reason::PolicyDeny,
            Reason::UserDenied,
            Reason::EmergencyStop,
            Reason::Timeout,
            Reason::TooManyPrompts,
            Reason::InvalidRequest,
            Reason::Cancelled,
            Reason::NoPrompter,
        ] {
            assert!(!r.allowed(), "{r:?}");
        }
    }
}
