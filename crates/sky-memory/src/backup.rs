//! Local backups, restore and crash recovery of `memory.db`.
//!
//! A backup is a compacted, verified copy made with `VACUUM INTO` through a
//! separate read-only connection, so the live database stays usable. Files
//! are written under a temporary name and renamed only after
//! `PRAGMA integrity_check` passed, so a crash never leaves a half-written
//! backup that looks valid.
//!
//! Crash recovery has two layers. SQLite's write-ahead log makes every commit
//! atomic, so a killed process never leaves a torn write. If the database file
//! itself is damaged, `sky-store` moves it aside on open and the newest backup
//! that verifies is restored into the new file, with a warning for the user.
//!
//! Deleting a memory does **not** remove it from older backups; they are
//! rotated out ([`MemoryConfig::backup_keep`]) or removed with
//! [`MemoryEngine::delete_backups`].

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::engine::{configure, MemoryEngine};
use crate::error::{MemoryError, Result};
use crate::schema::MEMORY_MIGRATIONS;

const BACKUP_DIR: &str = "backups";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    pub file_name: String,
    #[serde(skip)]
    pub path: PathBuf,
    /// Unix seconds, from the file name.
    pub created_at: i64,
    pub size: u64,
    /// Made automatically before a restore (not rotated like regular ones).
    pub safety: bool,
}

/// What [`MemoryEngine::maintenance`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintenanceReport {
    pub expired_deleted: u64,
    pub backup_created: Option<String>,
}

/// `(unix seconds, sequence within that second, is a safety backup)`.
fn parse_name(name: &str) -> Option<(i64, u32, bool)> {
    let stem = name.strip_suffix(".db")?;
    let (rest, safety) = match (
        stem.strip_prefix("memory-"),
        stem.strip_prefix("prerestore-"),
    ) {
        (Some(r), _) => (r, false),
        (_, Some(r)) => (r, true),
        _ => return None,
    };
    let mut parts = rest.split('-');
    let secs = parts.next()?.parse().ok()?;
    let seq = match parts.next() {
        Some(n) => n.parse().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some((secs, seq, safety))
}

/// Opens `path` read-only and checks that it is a healthy memory database
/// this build understands. Returns its schema version.
fn verify(path: &Path) -> Result<u32> {
    let conn = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|e| MemoryError::Format(format!("not a database: {e}")))?;
    let check: String = conn
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|e| MemoryError::Format(format!("integrity check failed: {e}")))?;
    if check != "ok" {
        return Err(MemoryError::Format(format!("integrity check: {check}")));
    }
    let version: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    if version == 0 || version as usize > MEMORY_MIGRATIONS.len() {
        return Err(MemoryError::Format(format!(
            "unsupported schema version {version}"
        )));
    }
    let has_memories: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'memories'",
        [],
        |r| r.get(0),
    )?;
    if has_memories == 0 {
        return Err(MemoryError::Format("not a Sky memory database".into()));
    }
    Ok(version)
}

impl MemoryEngine {
    fn backup_dir(&self) -> Result<PathBuf> {
        self.dir
            .as_ref()
            .map(|d| d.join(BACKUP_DIR))
            .ok_or_else(|| MemoryError::Invalid("memory has no storage folder this session".into()))
    }

    /// Writes a verified backup now and rotates old ones.
    pub fn create_backup(&self) -> Result<BackupInfo> {
        self.writable()?;
        let _guard = self.backup_lock.lock().unwrap_or_else(|e| e.into_inner());
        let info = self.write_backup("memory")?;
        self.set_last_backup_at(info.created_at)?;
        self.rotate_backups()?;
        Ok(info)
    }

    fn write_backup(&self, prefix: &str) -> Result<BackupInfo> {
        let dir = self.backup_dir()?;
        std::fs::create_dir_all(&dir)?;
        let source = self
            .dir
            .as_ref()
            .map(|d| d.join("memory.db"))
            .ok_or_else(|| MemoryError::Invalid("no storage folder".into()))?;
        let now = self.now();
        let mut n = 0;
        let (final_path, name) = loop {
            let name = if n == 0 {
                format!("{prefix}-{now}.db")
            } else {
                format!("{prefix}-{now}-{n}.db")
            };
            let p = dir.join(&name);
            if !p.exists() {
                break (p, name);
            }
            n += 1;
        };
        let tmp = dir.join(format!(".{name}.{}.partial", uuid::Uuid::new_v4().simple()));
        let _ = std::fs::remove_file(&tmp);
        {
            // A separate read-only connection: the live one is not blocked.
            let ro = Connection::open_with_flags(
                &source,
                OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )?;
            ro.busy_timeout(Duration::from_secs(10))?;
            ro.execute("VACUUM INTO ?1", [tmp.to_string_lossy().as_ref()])
                .inspect_err(|_| {
                    let _ = std::fs::remove_file(&tmp);
                })?;
        }
        if let Err(e) = verify(&tmp) {
            let _ = std::fs::remove_file(&tmp);
            return Err(e);
        }
        // Opened for writing: on Windows `sync_all` (FlushFileBuffers) on a read-only handle fails
        // with "Access is denied".
        std::fs::OpenOptions::new()
            .write(true)
            .open(&tmp)?
            .sync_all()?;
        std::fs::rename(&tmp, &final_path)?;
        let size = std::fs::metadata(&final_path)?.len();
        Ok(BackupInfo {
            file_name: name,
            path: final_path,
            created_at: now,
            size,
            safety: prefix != "memory",
        })
    }

    fn rotate_backups(&self) -> Result<()> {
        let keep = self.config().backup_keep as usize;
        let regular: Vec<BackupInfo> = self
            .list_backups()?
            .into_iter()
            .filter(|b| !b.safety)
            .collect();
        for old in regular.into_iter().skip(keep) {
            let _ = std::fs::remove_file(old.path);
        }
        Ok(())
    }

    /// Backups, newest first. Files that do not look like backups are ignored.
    pub fn list_backups(&self) -> Result<Vec<BackupInfo>> {
        let dir = match self.backup_dir() {
            Ok(d) => d,
            Err(_) => return Ok(Vec::new()),
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        let mut order: Vec<(i64, u32)> = Vec::new();
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some((created_at, seq, safety)) = parse_name(&name) {
                if let Ok(meta) = e.metadata() {
                    if meta.is_file() {
                        order.push((created_at, seq));
                        out.push(BackupInfo {
                            file_name: name,
                            path: e.path(),
                            created_at,
                            size: meta.len(),
                            safety,
                        });
                    }
                }
            }
        }
        let mut keyed: Vec<_> = order.into_iter().zip(out).collect();
        keyed.sort_by_key(|b| std::cmp::Reverse(b.0));
        Ok(keyed.into_iter().map(|(_, b)| b).collect())
    }

    /// Replaces the live memory with a backup. A safety backup of the current
    /// state is written first. Temporary memories are untouched.
    pub fn restore_backup(&self, file_name: &str) -> Result<BackupInfo> {
        self.writable()?;
        let info = self
            .list_backups()?
            .into_iter()
            .find(|b| b.file_name == file_name)
            .ok_or_else(|| MemoryError::NotFound(format!("backup {file_name}")))?;
        verify(&info.path)?;
        let _guard = self.backup_lock.lock().unwrap_or_else(|e| e.into_inner());
        // Best effort: an unreadable current database must not block a restore.
        let _ = self.write_backup("prerestore");
        self.restore_from(&info.path)?;
        Ok(info)
    }

    fn restore_from(&self, path: &Path) -> Result<()> {
        let remote_was_allowed = self.config().allow_remote;
        let src = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        let mut live = self.lock_mem();
        {
            let backup = Backup::new(&src, &mut live)?;
            backup.run_to_completion(256, Duration::from_millis(0), None)?;
        }
        sky_store::migrate(&mut live, MEMORY_MIGRATIONS)?;
        configure(&live, !self.is_volatile())?;
        drop(live);
        // A backup must not bring back a consent that was withdrawn since.
        let mut warnings = Vec::new();
        self.reload_config(&mut warnings);
        if self.config().allow_remote && !remote_was_allowed {
            self.update_config(crate::ConfigPatch {
                allow_remote: Some(false),
                ..Default::default()
            })?;
        }
        Ok(())
    }

    /// Restores the newest backup that verifies. `Ok(None)` when none does.
    pub(crate) fn restore_latest_backup(&self) -> Result<Option<BackupInfo>> {
        for b in self.list_backups()?.into_iter().filter(|b| !b.safety) {
            if verify(&b.path).is_ok() {
                self.restore_from(&b.path)?;
                return Ok(Some(b));
            }
        }
        Ok(None)
    }

    /// Creates a backup when automatic backups are on and the last one is
    /// older than the configured interval. Skipped while memory is empty.
    pub fn backup_if_due(&self) -> Result<Option<BackupInfo>> {
        let cfg = self.config();
        if cfg.auto_backup_hours == 0 || self.dir.is_none() || self.read_only_reason().is_some() {
            return Ok(None);
        }
        let now = self.now();
        let due = match self.last_backup_at()? {
            Some(last) => now - last >= i64::from(cfg.auto_backup_hours) * 3600,
            None => true,
        };
        if !due {
            return Ok(None);
        }
        // Another thread may have just made one; check again under the lock.
        let _guard = self.backup_lock.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(last) = self.last_backup_at()? {
            if now - last < i64::from(cfg.auto_backup_hours) * 3600 {
                return Ok(None);
            }
        }
        drop(_guard);
        let any: i64 =
            self.lock_mem()
                .query_row("SELECT EXISTS (SELECT 1 FROM memories)", [], |r| r.get(0))?;
        if any == 0 {
            return Ok(None);
        }
        self.create_backup().map(Some)
    }

    /// Deletes every backup file, including safety backups.
    pub fn delete_backups(&self) -> Result<usize> {
        let mut n = 0;
        for b in self.list_backups()? {
            if std::fs::remove_file(&b.path).is_ok() {
                n += 1;
            }
        }
        Ok(n)
    }

    /// Periodic housekeeping: expiry, automatic backup and a WAL checkpoint.
    /// Cheap enough to call every few minutes.
    pub fn maintenance(&self) -> Result<MaintenanceReport> {
        let purge = self.purge_expired()?;
        let backup = self.backup_if_due()?;
        if !self.is_volatile() {
            let _ = self
                .lock_mem()
                .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()));
        }
        Ok(MaintenanceReport {
            expired_deleted: purge.total(),
            backup_created: backup.map(|b| b.file_name),
        })
    }
}
