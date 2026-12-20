//! Persistence for the permission broker: stored decisions and the audit log.

use rusqlite::{params, Connection};
use sky_permissions::{
    AuditEntry, AuditSink, Capability, Mode, PolicyEntry, PolicyStore, Reason, Scope,
    StoreError as PolicyStoreError,
};

use crate::store::Store;
use crate::StoreError;

/// The audit log keeps at most this many decisions …
pub const AUDIT_MAX_ROWS: i64 = 5000;
/// … and none older than 90 days.
pub const AUDIT_MAX_AGE_MS: i64 = 90 * 24 * 60 * 60 * 1000;

fn policy_error(e: StoreError) -> PolicyStoreError {
    PolicyStoreError(e.to_string())
}

fn sql_error(e: rusqlite::Error) -> PolicyStoreError {
    policy_error(e.into())
}

impl PolicyStore for Store {
    fn load(&self) -> Result<(Vec<PolicyEntry>, Vec<String>), PolicyStoreError> {
        let conn = self.conn();
        let mut stmt = conn
            .prepare("SELECT capability, scope, mode, created_at FROM permission_policy")
            .map_err(sql_error)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            })
            .map_err(sql_error)?;
        let mut entries = Vec::new();
        let mut warnings = Vec::new();
        for row in rows {
            let (capability, scope, mode, created_at) = row.map_err(sql_error)?;
            let parsed = (
                capability.parse::<Capability>(),
                scope.parse::<Scope>(),
                Mode::from_id(&mode),
            );
            match parsed {
                (Ok(capability), Ok(scope), Some(mode)) => entries.push(PolicyEntry {
                    capability,
                    scope,
                    mode,
                    created_at: u64::try_from(created_at).unwrap_or_default(),
                }),
                _ => warnings.push(format!(
                    "Ignored a stored permission that this version of Sky does not understand ({capability})."
                )),
            }
        }
        Ok((entries, warnings))
    }

    fn save(&self, entry: &PolicyEntry) -> Result<(), PolicyStoreError> {
        self.writable().map_err(policy_error)?;
        self.conn()
            .execute(
                "INSERT INTO permission_policy (capability, scope, mode, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (capability, scope)
                 DO UPDATE SET mode = excluded.mode, created_at = excluded.created_at",
                params![
                    entry.capability.id(),
                    entry.scope.to_string(),
                    entry.mode.id(),
                    i64::try_from(entry.created_at).unwrap_or(i64::MAX),
                ],
            )
            .map_err(sql_error)?;
        Ok(())
    }

    fn remove(&self, capability: Capability, scope: &Scope) -> Result<bool, PolicyStoreError> {
        self.writable().map_err(policy_error)?;
        let n = self
            .conn()
            .execute(
                "DELETE FROM permission_policy WHERE capability = ?1 AND scope = ?2",
                params![capability.id(), scope.to_string()],
            )
            .map_err(sql_error)?;
        Ok(n > 0)
    }

    fn remove_capability(&self, capability: Capability) -> Result<usize, PolicyStoreError> {
        self.writable().map_err(policy_error)?;
        self.conn()
            .execute(
                "DELETE FROM permission_policy WHERE capability = ?1",
                params![capability.id()],
            )
            .map_err(sql_error)
    }

    fn clear(&self) -> Result<usize, PolicyStoreError> {
        self.writable().map_err(policy_error)?;
        self.conn()
            .execute("DELETE FROM permission_policy", [])
            .map_err(sql_error)
    }
}

fn reason_id(reason: Reason) -> String {
    serde_json::to_value(reason)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn insert_audit(conn: &Connection, e: &AuditEntry) -> rusqlite::Result<()> {
    let at = i64::try_from(e.at_ms).unwrap_or(i64::MAX);
    conn.execute(
        "INSERT INTO permission_audit (at_ms, capability, scope, source, tainted, allowed, reason)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![
            at,
            e.capability.id(),
            e.scope,
            e.source,
            e.tainted,
            e.allowed,
            reason_id(e.reason),
        ],
    )?;
    conn.execute(
        "DELETE FROM permission_audit
         WHERE id <= (SELECT MAX(id) FROM permission_audit) - ?1 OR at_ms < ?2",
        params![AUDIT_MAX_ROWS, at.saturating_sub(AUDIT_MAX_AGE_MS)],
    )?;
    Ok(())
}

impl AuditSink for Store {
    fn record(&self, entry: &AuditEntry) {
        if self.writable().is_err() {
            return;
        }
        if let Err(e) = insert_audit(&self.conn(), entry) {
            eprintln!("sky: could not record a permission decision: {e}");
        }
    }

    fn recent(&self, limit: usize) -> Vec<AuditEntry> {
        let conn = self.conn();
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let Ok(mut stmt) = conn.prepare(
            "SELECT at_ms, capability, scope, source, tainted, allowed, reason
             FROM permission_audit ORDER BY id DESC LIMIT ?1",
        ) else {
            return Vec::new();
        };
        let rows = stmt.query_map([limit], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, bool>(4)?,
                r.get::<_, bool>(5)?,
                r.get::<_, String>(6)?,
            ))
        });
        let Ok(rows) = rows else {
            return Vec::new();
        };
        rows.filter_map(Result::ok)
            .filter_map(|(at, cap, scope, source, tainted, allowed, reason)| {
                Some(AuditEntry {
                    at_ms: u64::try_from(at).unwrap_or_default(),
                    capability: cap.parse().ok()?,
                    scope,
                    source,
                    tainted,
                    allowed,
                    reason: serde_json::from_value(serde_json::Value::String(reason)).ok()?,
                })
            })
            .collect()
    }

    fn clear(&self) {
        if self.writable().is_ok() {
            let _ = self.conn().execute("DELETE FROM permission_audit", []);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sky_permissions::{Broker, Config, Request};

    use super::*;

    fn mem() -> Store {
        Store::open_in_memory().store
    }

    /// `/a` is not absolute on Windows, so a drive is added there.
    fn path_scope(p: &str) -> String {
        if cfg!(windows) {
            format!("path:C:{p}")
        } else {
            format!("path:{p}")
        }
    }

    fn entry(cap: Capability, scope: &str, mode: Mode) -> PolicyEntry {
        PolicyEntry {
            capability: cap,
            scope: scope.parse().unwrap(),
            mode,
            created_at: 7,
        }
    }

    #[test]
    fn policies_round_trip_and_replace_by_key() {
        let store = mem();
        store
            .save(&entry(
                Capability::FileRead,
                &path_scope("/a"),
                Mode::AllowAlways,
            ))
            .unwrap();
        store
            .save(&entry(
                Capability::FileRead,
                &path_scope("/a"),
                Mode::DenyAlways,
            ))
            .unwrap();
        store
            .save(&entry(Capability::AudioRecord, "*", Mode::AskAlways))
            .unwrap();
        let (mut loaded, warnings) = PolicyStore::load(&store).unwrap();
        loaded.sort_by_key(|e| e.capability);
        assert!(warnings.is_empty());
        assert_eq!(
            loaded,
            [
                entry(Capability::AudioRecord, "*", Mode::AskAlways),
                entry(Capability::FileRead, &path_scope("/a"), Mode::DenyAlways),
            ]
        );
        assert!(store
            .remove(Capability::FileRead, &path_scope("/a").parse().unwrap())
            .unwrap());
        assert_eq!(store.remove_capability(Capability::AudioRecord).unwrap(), 1);
        assert_eq!(PolicyStore::clear(&store).unwrap(), 0);
    }

    #[test]
    fn unknown_rows_are_reported_not_applied() {
        let store = mem();
        store.with_conn(|c| {
            c.execute(
                "INSERT INTO permission_policy VALUES ('shell.root', '*', 'allow_always', 0),
                 ('file.read', 'path:relative', 'allow_always', 0),
                 ('file.read', 'path:/x', 'allow_forever', 0)",
                [],
            )
            .unwrap();
        });
        let (loaded, warnings) = PolicyStore::load(&store).unwrap();
        assert!(loaded.is_empty());
        assert_eq!(warnings.len(), 3);
    }

    #[test]
    fn decisions_survive_a_restart_through_the_broker() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        {
            let store = Arc::new(Store::open(&path).store);
            let (broker, _) = Broker::new(store.clone(), store, Config::default());
            broker
                .set_policy(
                    Capability::FileRead,
                    path_scope("/docs").parse().unwrap(),
                    Mode::AllowAlways,
                )
                .unwrap();
        }
        let store = Arc::new(Store::open(&path).store);
        let (broker, warnings) = Broker::new(store.clone(), store.clone(), Config::default());
        assert!(warnings.is_empty(), "{warnings:?}");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let auth = rt
            .block_on(
                broker.authorize(
                    Request::new(
                        Capability::FileRead,
                        path_scope("/docs/a.txt").parse().unwrap(),
                    )
                    .source("test")
                    .summary("SECRET summary"),
                ),
            )
            .unwrap();
        assert_eq!(auth.reason(), Reason::GrantAlways);
        let log = store.recent(10);
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].reason, Reason::GrantAlways);
        assert_eq!(log[0].scope, path_scope("/docs/a.txt"));
        // The summary is never written to the database.
        let raw = std::fs::read(&path).unwrap();
        assert!(!raw.windows(6).any(|w| w == b"SECRET"));
    }

    #[test]
    fn audit_is_bounded_and_can_be_cleared() {
        let store = mem();
        let e = AuditEntry {
            at_ms: 1_000_000_000_000,
            capability: Capability::InputMouse,
            scope: "app:x".into(),
            source: "test".into(),
            tainted: true,
            allowed: false,
            reason: Reason::UserDenied,
        };
        for i in 0..(AUDIT_MAX_ROWS + 10) {
            let mut e = e.clone();
            e.at_ms += u64::try_from(i).unwrap();
            store.record(&e);
        }
        let count: i64 = store.with_conn(|c| {
            c.query_row("SELECT COUNT(*) FROM permission_audit", [], |r| r.get(0))
                .unwrap()
        });
        assert_eq!(count, AUDIT_MAX_ROWS);
        let newest = store.recent(1);
        assert_eq!(newest[0].reason, Reason::UserDenied);
        assert!(newest[0].tainted && !newest[0].allowed);
        // Entries older than the age limit are dropped.
        let mut late = e.clone();
        late.at_ms += u64::try_from(AUDIT_MAX_AGE_MS).unwrap() + 1_000_000;
        store.record(&late);
        assert_eq!(store.recent(usize::MAX).len(), 1);
        AuditSink::clear(&store);
        assert!(store.recent(10).is_empty());
    }
}
