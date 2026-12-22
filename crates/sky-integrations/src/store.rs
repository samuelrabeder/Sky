//! Persistent state of the integration host: installed extensions, enabled
//! flags, permission grants and the activity log.
//!
//! The host keeps its own SQLite file (`integrations.db`) so its migrations
//! never collide with other crates' schemas.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use sky_integration_sdk::{ManifestOrigin, PermissionKind};

/// Entry `i` upgrades the schema from version `i` to `i + 1`. Never edit a
/// shipped script; append a new one.
const MIGRATIONS: &[&str] = &["
    CREATE TABLE registry (
        id           TEXT PRIMARY KEY NOT NULL,
        origin       TEXT NOT NULL,            -- builtin | user
        manifest     TEXT,                     -- JSON, user extensions only
        enabled      INTEGER NOT NULL DEFAULT 0,
        installed_at INTEGER NOT NULL,         -- unix ms
        last_error   TEXT
    );
    CREATE TABLE grants (
        id             INTEGER PRIMARY KEY AUTOINCREMENT,
        integration_id TEXT NOT NULL,
        kind           TEXT NOT NULL,
        scope          TEXT NOT NULL,
        granted_at     INTEGER NOT NULL,       -- unix ms
        expires_at     INTEGER,                -- unix ms
        UNIQUE (integration_id, kind, scope)
    );
    CREATE TABLE audit_log (
        id             INTEGER PRIMARY KEY AUTOINCREMENT,
        ts             INTEGER NOT NULL,       -- unix ms
        integration_id TEXT NOT NULL,
        event          TEXT NOT NULL,
        tool           TEXT,
        outcome        TEXT NOT NULL,
        duration_ms    INTEGER,
        detail         TEXT NOT NULL
    );
    CREATE INDEX audit_by_integration ON audit_log (integration_id, id);
"];

pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("integration database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("could not prepare the integration database file: {0}")]
    Io(std::io::Error),
    #[error("integration database has schema version {found}, this Sky supports up to {SCHEMA_VERSION}; update Sky")]
    NewerSchema { found: u32 },
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

/// A permission the user granted to an integration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Grant {
    pub id: i64,
    pub integration_id: String,
    pub kind: PermissionKind,
    pub scope: String,
    pub granted_at: i64,
    pub expires_at: Option<i64>,
}

impl Grant {
    pub fn is_active(&self, now: i64) -> bool {
        self.expires_at.is_none_or(|e| e > now)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuditEvent {
    Installed,
    Uninstalled,
    Enabled,
    Disabled,
    Granted,
    Revoked,
    CredentialSet,
    CredentialRemoved,
    ConnectionCheck,
    ToolCall,
    Denied,
}

impl AuditEvent {
    fn as_str(self) -> &'static str {
        match self {
            AuditEvent::Installed => "installed",
            AuditEvent::Uninstalled => "uninstalled",
            AuditEvent::Enabled => "enabled",
            AuditEvent::Disabled => "disabled",
            AuditEvent::Granted => "granted",
            AuditEvent::Revoked => "revoked",
            AuditEvent::CredentialSet => "credentialSet",
            AuditEvent::CredentialRemoved => "credentialRemoved",
            AuditEvent::ConnectionCheck => "connectionCheck",
            AuditEvent::ToolCall => "toolCall",
            AuditEvent::Denied => "denied",
        }
    }

    fn parse(s: &str) -> Option<Self> {
        use AuditEvent::*;
        [
            Installed,
            Uninstalled,
            Enabled,
            Disabled,
            Granted,
            Revoked,
            CredentialSet,
            CredentialRemoved,
            ConnectionCheck,
            ToolCall,
            Denied,
        ]
        .into_iter()
        .find(|e| e.as_str() == s)
    }
}

/// One line of the user-visible activity log. Never holds argument values,
/// file contents or secrets: only the event, the tool, the outcome and the
/// targets the integration reported.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub id: i64,
    pub ts: i64,
    pub integration_id: String,
    pub event: AuditEvent,
    pub tool: Option<String>,
    /// `ok` or an error kind in camelCase.
    pub outcome: String,
    pub duration_ms: Option<u64>,
    pub detail: String,
}

/// Filter for [`IntegrationStore::audit`].
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditQuery {
    pub integration_id: Option<String>,
    /// Return entries with an id lower than this (paging backwards).
    pub before_id: Option<i64>,
    /// Defaults to 100, at most 1000.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone)]
pub(crate) struct RegistryRow {
    pub enabled: bool,
}

const MAX_DETAIL_CHARS: usize = 1000;

fn clip(s: &str) -> String {
    let cleaned: String = s.chars().filter(|c| !c.is_control()).collect();
    if cleaned.chars().count() > MAX_DETAIL_CHARS {
        cleaned.chars().take(MAX_DETAIL_CHARS).collect::<String>() + "…"
    } else {
        cleaned
    }
}

/// Owner-only file modes (Unix). On Windows and macOS the per-user data
/// folders are already private to the user.
mod private {
    use std::path::Path;

    #[cfg(unix)]
    pub(super) fn restrict(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)) {
            eprintln!("sky: could not restrict access to {}: {e}", path.display());
        }
    }

    #[cfg(not(unix))]
    pub(super) fn restrict(_path: &Path, _mode: u32) {}

    /// Creates the file with mode 0600 if it does not exist yet.
    pub(super) fn create_file(path: &Path) -> std::io::Result<()> {
        let mut options = std::fs::OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        options.open(path).map(|_| ())
    }
}

pub struct IntegrationStore {
    conn: Mutex<Connection>,
}

impl IntegrationStore {
    /// Opens (and migrates) the database file. A database written by a newer
    /// Sky is refused rather than modified.
    ///
    /// The file holds the activity log and installed manifests (which include
    /// commands and folders), so like `sky.db` it is readable by its owner
    /// only (0600; a directory created here gets 0700) and uses
    /// `secure_delete`: removed rows are overwritten, not left in free pages.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            let created = !dir.exists();
            std::fs::create_dir_all(dir).map_err(StoreError::Io)?;
            if created {
                private::restrict(dir, 0o700);
            }
        }
        // Create the file private from the start, so there is no window in
        // which another account could read a fresh, world-readable file.
        private::create_file(path).map_err(StoreError::Io)?;
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(3))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        let store = Self::init(conn)?;
        // The journal files SQLite creates now copy the database file's mode;
        // set it explicitly in case the umask or a filesystem differs.
        for suffix in ["", "-wal", "-shm"] {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            let file = std::path::PathBuf::from(name);
            if file.exists() {
                private::restrict(&file, 0o600);
            }
        }
        Ok(store)
    }

    pub fn open_in_memory() -> Result<Self, StoreError> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self, StoreError> {
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.pragma_update(None, "secure_delete", true)?;
        let version: u32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > SCHEMA_VERSION {
            return Err(StoreError::NewerSchema { found: version });
        }
        for (i, script) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = conn.transaction()?;
            tx.execute_batch(script)?;
            tx.pragma_update(None, "user_version", (i + 1) as u32)?;
            tx.commit()?;
        }
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves SQLite itself consistent
        // (statements are atomic), so continuing with the inner value is safe.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    // ---- registry ------------------------------------------------------

    pub(crate) fn registry_get(&self, id: &str) -> Result<Option<RegistryRow>, StoreError> {
        Ok(self
            .conn()
            .query_row("SELECT enabled FROM registry WHERE id = ?1", [id], |r| {
                Ok(RegistryRow {
                    enabled: r.get::<_, i64>(0)? != 0,
                })
            })
            .optional()?)
    }

    pub(crate) fn registry_upsert(
        &self,
        id: &str,
        origin: ManifestOrigin,
        manifest: Option<&str>,
    ) -> Result<(), StoreError> {
        let origin = match origin {
            ManifestOrigin::Builtin => "builtin",
            ManifestOrigin::User => "user",
        };
        self.conn().execute(
            "INSERT INTO registry (id, origin, manifest, enabled, installed_at)
             VALUES (?1, ?2, ?3, 0, ?4)
             ON CONFLICT(id) DO UPDATE SET origin = excluded.origin, manifest = excluded.manifest",
            params![id, origin, manifest, now_ms()],
        )?;
        Ok(())
    }

    pub(crate) fn set_enabled(
        &self,
        id: &str,
        enabled: bool,
        last_error: Option<&str>,
    ) -> Result<(), StoreError> {
        self.conn().execute(
            "UPDATE registry SET enabled = ?2, last_error = ?3 WHERE id = ?1",
            params![id, enabled as i64, last_error.map(clip)],
        )?;
        Ok(())
    }

    pub(crate) fn registry_remove(&self, id: &str) -> Result<(), StoreError> {
        self.conn()
            .execute("DELETE FROM registry WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Manifests of user-installed extensions, as stored.
    pub(crate) fn user_manifests(&self) -> Result<Vec<(String, String)>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, manifest FROM registry WHERE origin = 'user' AND manifest IS NOT NULL ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    // ---- grants --------------------------------------------------------

    pub(crate) fn insert_grant(
        &self,
        integration_id: &str,
        kind: PermissionKind,
        scope: &str,
        expires_at: Option<i64>,
    ) -> Result<Grant, StoreError> {
        let now = now_ms();
        let conn = self.conn();
        conn.execute(
            "INSERT INTO grants (integration_id, kind, scope, granted_at, expires_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(integration_id, kind, scope)
             DO UPDATE SET granted_at = excluded.granted_at, expires_at = excluded.expires_at",
            params![integration_id, kind.as_str(), scope, now, expires_at],
        )?;
        let id: i64 = conn.query_row(
            "SELECT id FROM grants WHERE integration_id = ?1 AND kind = ?2 AND scope = ?3",
            params![integration_id, kind.as_str(), scope],
            |r| r.get(0),
        )?;
        Ok(Grant {
            id,
            integration_id: integration_id.to_owned(),
            kind,
            scope: scope.to_owned(),
            granted_at: now,
            expires_at,
        })
    }

    /// All grants (including expired ones; callers filter with
    /// [`Grant::is_active`]). Rows with an unknown kind are skipped.
    pub fn grants(&self, integration_id: &str) -> Result<Vec<Grant>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, kind, scope, granted_at, expires_at FROM grants
             WHERE integration_id = ?1 ORDER BY id",
        )?;
        let rows = stmt
            .query_map([integration_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, kind, scope, granted_at, expires_at)| {
                Some(Grant {
                    id,
                    integration_id: integration_id.to_owned(),
                    kind: PermissionKind::parse(&kind)?,
                    scope,
                    granted_at,
                    expires_at,
                })
            })
            .collect())
    }

    pub(crate) fn delete_grant(
        &self,
        integration_id: &str,
        grant_id: i64,
    ) -> Result<bool, StoreError> {
        Ok(self.conn().execute(
            "DELETE FROM grants WHERE id = ?1 AND integration_id = ?2",
            params![grant_id, integration_id],
        )? > 0)
    }

    pub(crate) fn delete_grants_where(
        &self,
        integration_id: &str,
        kind: Option<PermissionKind>,
    ) -> Result<usize, StoreError> {
        let n = match kind {
            Some(k) => self.conn().execute(
                "DELETE FROM grants WHERE integration_id = ?1 AND kind = ?2",
                params![integration_id, k.as_str()],
            )?,
            None => self.conn().execute(
                "DELETE FROM grants WHERE integration_id = ?1",
                [integration_id],
            )?,
        };
        Ok(n)
    }

    // ---- audit log -----------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn append_audit(
        &self,
        integration_id: &str,
        event: AuditEvent,
        tool: Option<&str>,
        outcome: &str,
        duration_ms: Option<u64>,
        detail: &str,
    ) -> Result<i64, StoreError> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO audit_log (ts, integration_id, event, tool, outcome, duration_ms, detail)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                now_ms(),
                integration_id,
                event.as_str(),
                tool,
                outcome,
                duration_ms.map(|d| i64::try_from(d).unwrap_or(i64::MAX)),
                clip(detail)
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn audit(&self, query: &AuditQuery) -> Result<Vec<AuditEntry>, StoreError> {
        let limit = query.limit.unwrap_or(100).clamp(1, 1000);
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, ts, integration_id, event, tool, outcome, duration_ms, detail
             FROM audit_log
             WHERE (?1 IS NULL OR integration_id = ?1) AND (?2 IS NULL OR id < ?2)
             ORDER BY id DESC LIMIT ?3",
        )?;
        let rows = stmt
            .query_map(params![query.integration_id, query.before_id, limit], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<i64>>(6)?,
                    r.get::<_, String>(7)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(id, ts, iid, event, tool, outcome, dur, detail)| {
                Some(AuditEntry {
                    id,
                    ts,
                    integration_id: iid,
                    event: AuditEvent::parse(&event)?,
                    tool,
                    outcome,
                    duration_ms: dur.map(|d| u64::try_from(d).unwrap_or(0)),
                    detail,
                })
            })
            .collect())
    }

    /// Deletes entries older than `max_age` and keeps at most `max_rows`.
    pub fn prune_audit(&self, max_rows: usize, max_age: Duration) -> Result<usize, StoreError> {
        let cutoff = now_ms() - i64::try_from(max_age.as_millis()).unwrap_or(i64::MAX);
        let conn = self.conn();
        let by_age = conn.execute("DELETE FROM audit_log WHERE ts < ?1", [cutoff])?;
        let by_count = conn.execute(
            "DELETE FROM audit_log WHERE id <= (
                 SELECT id FROM audit_log ORDER BY id DESC LIMIT 1 OFFSET ?1
             )",
            [i64::try_from(max_rows).unwrap_or(i64::MAX)],
        )?;
        Ok(by_age + by_count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_and_reopens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("integrations.db");
        {
            let s = IntegrationStore::open(&path).unwrap();
            s.registry_upsert("sky.filesystem", ManifestOrigin::Builtin, None)
                .unwrap();
            s.set_enabled("sky.filesystem", true, None).unwrap();
        }
        let s = IntegrationStore::open(&path).unwrap();
        let row = s.registry_get("sky.filesystem").unwrap().unwrap();
        assert!(row.enabled);
    }

    #[cfg(unix)]
    #[test]
    fn database_files_are_private_and_deletes_are_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("sky-data");
        let path = data.join("integrations.db");
        let s = IntegrationStore::open(&path).unwrap();
        s.registry_upsert("x", ManifestOrigin::User, Some("{}"))
            .unwrap();
        assert_eq!(mode(&data), 0o700, "a directory created here is private");
        assert_eq!(mode(&path), 0o600);
        for suffix in ["-wal", "-shm"] {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            let f = std::path::PathBuf::from(name);
            if f.exists() {
                assert_eq!(mode(&f), 0o600, "{suffix} must be owner-only");
            }
        }
        let on: i64 = s
            .conn()
            .query_row("PRAGMA secure_delete", [], |r| r.get(0))
            .unwrap();
        assert_eq!(on, 1);
    }

    #[cfg(unix)]
    #[test]
    fn an_existing_directory_keeps_its_mode() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        IntegrationStore::open(&dir.path().join("integrations.db")).unwrap();
        let mode = std::fs::metadata(dir.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o755);
    }

    #[test]
    fn refuses_newer_schema() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("integrations.db");
        {
            let c = Connection::open(&path).unwrap();
            c.pragma_update(None, "user_version", 99).unwrap();
        }
        assert!(matches!(
            IntegrationStore::open(&path),
            Err(StoreError::NewerSchema { found: 99 })
        ));
    }

    #[test]
    fn grants_upsert_list_delete() {
        let s = IntegrationStore::open_in_memory().unwrap();
        let g1 = s
            .insert_grant("a.b", PermissionKind::Network, "api.github.com", None)
            .unwrap();
        let g2 = s
            .insert_grant("a.b", PermissionKind::Network, "api.github.com", Some(5))
            .unwrap();
        assert_eq!(g1.id, g2.id, "re-granting updates the existing row");
        s.insert_grant("a.b", PermissionKind::FsRead, "/x", None)
            .unwrap();
        s.insert_grant("c.d", PermissionKind::FsRead, "/x", None)
            .unwrap();
        let grants = s.grants("a.b").unwrap();
        assert_eq!(grants.len(), 2);
        assert!(!grants[0].is_active(10));
        assert!(grants[1].is_active(10));
        assert!(
            !s.delete_grant("c.d", g1.id).unwrap(),
            "cannot delete another integration's grant"
        );
        assert!(s.delete_grant("a.b", g1.id).unwrap());
        assert_eq!(s.delete_grants_where("a.b", None).unwrap(), 1);
        assert_eq!(s.grants("c.d").unwrap().len(), 1);
    }

    #[test]
    fn audit_query_and_prune() {
        let s = IntegrationStore::open_in_memory().unwrap();
        for i in 0..10 {
            let id = if i % 2 == 0 { "a.b" } else { "c.d" };
            s.append_audit(
                id,
                AuditEvent::ToolCall,
                Some("t"),
                "ok",
                Some(i),
                "line\nbreak",
            )
            .unwrap();
        }
        let all = s.audit(&AuditQuery::default()).unwrap();
        assert_eq!(all.len(), 10);
        assert!(all[0].id > all[9].id, "newest first");
        assert_eq!(all[0].detail, "linebreak");
        let only = s
            .audit(&AuditQuery {
                integration_id: Some("a.b".into()),
                limit: Some(2),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(only.len(), 2);
        let older = s
            .audit(&AuditQuery {
                before_id: Some(only[1].id),
                integration_id: Some("a.b".into()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(older.len(), 3);
        s.prune_audit(4, Duration::from_secs(3600)).unwrap();
        assert_eq!(s.audit(&AuditQuery::default()).unwrap().len(), 4);
    }
}
