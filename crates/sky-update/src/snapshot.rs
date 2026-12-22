//! Copies of the user's data taken before an update, and restoring them.
//!
//! A snapshot holds `sky.db` (copied with `VACUUM INTO`, so it is consistent
//! even while Sky has the database open) and `providers.json`. API keys are in
//! the OS credential store, which an update does not touch, so they are not
//! part of a snapshot.
//!
//! Nothing is ever deleted by a restore: the files it replaces are renamed to
//! `<name>.before-restore-<time>`.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

/// Database file name inside the data directory.
pub const DB_FILE: &str = "sky.db";
/// Provider configuration inside the config directory.
pub const PROVIDERS_FILE: &str = "providers.json";
/// Folder of the data directory that holds the snapshots.
pub const BACKUP_DIR: &str = "backups";
/// How many snapshots are kept.
pub const KEEP: usize = 3;
const MANIFEST: &str = "manifest.json";
const FORMAT: u32 = 1;

/// Where the data of one installation lives.
#[derive(Debug, Clone)]
pub struct DataLocations {
    pub data_dir: PathBuf,
    pub config_dir: PathBuf,
}

impl DataLocations {
    fn backups(&self) -> PathBuf {
        self.data_dir.join(BACKUP_DIR)
    }

    fn live_path(&self, name: &str) -> Option<PathBuf> {
        match name {
            DB_FILE => Some(self.data_dir.join(DB_FILE)),
            PROVIDERS_FILE => Some(self.config_dir.join(PROVIDERS_FILE)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format: u32,
    pub id: String,
    pub created_at: i64,
    pub from_version: String,
    pub to_version: String,
    pub reason: String,
    /// `PRAGMA user_version` of the copied database.
    pub db_schema_version: Option<u32>,
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub dir: PathBuf,
    pub manifest: Manifest,
}

#[derive(Debug, thiserror::Error)]
pub enum SnapshotError {
    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: io::Error,
    },
    #[error("could not copy the database: {0}")]
    Database(String),
    #[error("snapshot {0:?} does not exist or is incomplete")]
    NotFound(String),
    #[error("invalid {0}: {1}")]
    Invalid(&'static str, String),
}

fn io_err(context: impl Into<String>) -> impl FnOnce(io::Error) -> SnapshotError {
    let context = context.into();
    move |source| SnapshotError::Io { context, source }
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or_default()
}

/// Only characters that are safe in a folder name on every platform.
fn check_label(what: &'static str, s: &str) -> Result<(), SnapshotError> {
    let ok = !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if ok {
        Ok(())
    } else {
        Err(SnapshotError::Invalid(what, s.to_owned()))
    }
}

/// Takes a snapshot of the current data. Returns `Ok(None)` when there is
/// nothing to copy (a fresh install has no data yet).
pub fn create(
    loc: &DataLocations,
    from_version: &str,
    to_version: &str,
    reason: &str,
) -> Result<Option<Snapshot>, SnapshotError> {
    check_label("version", from_version)?;
    check_label("version", to_version)?;
    let db = loc.data_dir.join(DB_FILE);
    let providers = loc.config_dir.join(PROVIDERS_FILE);
    if !db.is_file() && !providers.is_file() {
        return Ok(None);
    }

    let created_at = now_secs();
    let mut id = format!("{created_at:012}-{from_version}-to-{to_version}");
    let backups = loc.backups();
    fs::create_dir_all(&backups).map_err(io_err(format!("creating {}", backups.display())))?;
    // Snapshots hold the database and provider list: owner-only.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&backups, fs::Permissions::from_mode(0o700))
            .map_err(io_err(format!("protecting {}", backups.display())))?;
    }
    let mut n = 1;
    while backups.join(&id).exists() {
        id = format!("{created_at:012}-{from_version}-to-{to_version}-{n}");
        n += 1;
    }
    let partial = backups.join(format!("{id}.partial"));
    let _ = fs::remove_dir_all(&partial);
    fs::create_dir(&partial).map_err(io_err(format!("creating {}", partial.display())))?;

    let result = (|| {
        let mut files = Vec::new();
        let mut schema = None;
        if db.is_file() {
            schema = copy_database(&db, &partial.join(DB_FILE))?;
            files.push(DB_FILE.to_owned());
        }
        if providers.is_file() {
            fs::copy(&providers, partial.join(PROVIDERS_FILE))
                .map_err(io_err(format!("copying {}", providers.display())))?;
            files.push(PROVIDERS_FILE.to_owned());
        }
        let manifest = Manifest {
            format: FORMAT,
            id: id.clone(),
            created_at,
            from_version: from_version.to_owned(),
            to_version: to_version.to_owned(),
            reason: reason.chars().take(200).collect(),
            db_schema_version: schema,
            files,
        };
        let text = serde_json::to_string_pretty(&manifest)
            .map_err(|e| SnapshotError::Invalid("manifest", e.to_string()))?;
        fs::write(partial.join(MANIFEST), text).map_err(io_err("writing the manifest"))?;
        restrict(&partial)?;
        let dir = backups.join(&id);
        fs::rename(&partial, &dir).map_err(io_err("finishing the snapshot"))?;
        Ok(Snapshot { dir, manifest })
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&partial);
    }
    let snapshot = result?;
    // Pruning is housekeeping; a failure must not fail the snapshot.
    let _ = prune(loc, KEEP);
    Ok(Some(snapshot))
}

/// Makes a finished snapshot owner-only (folder 700, files 600). The backups
/// folder is already 700; this keeps the copies private even if the folder is
/// moved or its mode is changed, and a restored file inherits 600.
fn restrict(dir: &Path) -> Result<(), SnapshotError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for entry in fs::read_dir(dir).map_err(io_err(format!("reading {}", dir.display())))? {
            let path = entry
                .map_err(io_err(format!("reading {}", dir.display())))?
                .path();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))
                .map_err(io_err(format!("protecting {}", path.display())))?;
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
            .map_err(io_err(format!("protecting {}", dir.display())))?;
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

/// Copies a live database consistently and returns its schema version.
fn copy_database(db: &Path, target: &Path) -> Result<Option<u32>, SnapshotError> {
    let conn = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| SnapshotError::Database(e.to_string()))?;
    conn.busy_timeout(std::time::Duration::from_secs(3))
        .map_err(|e| SnapshotError::Database(e.to_string()))?;
    let sql = format!(
        "VACUUM INTO '{}'",
        target.to_string_lossy().replace('\'', "''")
    );
    conn.execute_batch(&sql)
        .map_err(|e| SnapshotError::Database(e.to_string()))?;
    let copy = Connection::open_with_flags(target, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| SnapshotError::Database(e.to_string()))?;
    let version: u32 = copy
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| SnapshotError::Database(e.to_string()))?;
    let check: String = copy
        .query_row("PRAGMA integrity_check", [], |r| r.get(0))
        .map_err(|e| SnapshotError::Database(e.to_string()))?;
    if check != "ok" {
        return Err(SnapshotError::Database(format!(
            "the copy failed its integrity check: {check}"
        )));
    }
    Ok(Some(version))
}

fn read_manifest(dir: &Path) -> Option<Manifest> {
    let text = fs::read_to_string(dir.join(MANIFEST)).ok()?;
    let m: Manifest = serde_json::from_str(&text).ok()?;
    let expected = dir.file_name()?.to_string_lossy();
    (m.format == FORMAT && m.id == expected && check_label("id", &m.id).is_ok()).then_some(m)
}

/// All complete snapshots, newest first.
pub fn list(loc: &DataLocations) -> Vec<Snapshot> {
    let Ok(entries) = fs::read_dir(loc.backups()) else {
        return Vec::new();
    };
    let mut out: Vec<Snapshot> = entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let dir = e.path();
            read_manifest(&dir).map(|manifest| Snapshot { dir, manifest })
        })
        .collect();
    out.sort_by(|a, b| b.manifest.id.cmp(&a.manifest.id));
    out
}

pub fn find(loc: &DataLocations, id: &str) -> Result<Snapshot, SnapshotError> {
    check_label("snapshot id", id)?;
    list(loc)
        .into_iter()
        .find(|s| s.manifest.id == id)
        .ok_or_else(|| SnapshotError::NotFound(id.to_owned()))
}

/// Deletes all but the newest `keep` snapshots (and any leftover partial
/// ones). Only folders that this module created are touched.
pub fn prune(loc: &DataLocations, keep: usize) -> io::Result<()> {
    if let Ok(entries) = fs::read_dir(loc.backups()) {
        for e in entries.filter_map(Result::ok) {
            if e.file_name().to_string_lossy().ends_with(".partial") && e.path().is_dir() {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
    for old in list(loc).into_iter().skip(keep) {
        fs::remove_dir_all(&old.dir)?;
    }
    Ok(())
}

/// What a restore changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restored {
    pub restored: Vec<String>,
    /// Files that were in the way, kept under a new name.
    pub kept: Vec<PathBuf>,
}

/// Puts a snapshot's files back. The live files are renamed, not deleted, and
/// the database's `-wal`/`-shm`/`-journal` companions go with the database: a
/// leftover write-ahead log from the newer file would be applied to the older
/// one and corrupt it.
pub fn restore(loc: &DataLocations, snapshot: &Snapshot) -> Result<Restored, SnapshotError> {
    let stamp = now_secs();
    let mut restored = Vec::new();
    let mut kept = Vec::new();
    for name in &snapshot.manifest.files {
        let Some(target) = loc.live_path(name) else {
            return Err(SnapshotError::Invalid("file in manifest", name.clone()));
        };
        let source = snapshot.dir.join(name);
        if !source.is_file() {
            return Err(SnapshotError::NotFound(format!(
                "{}/{name}",
                snapshot.manifest.id
            )));
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(io_err(format!("creating {}", parent.display())))?;
        }
        let tmp = target.with_file_name(format!("{name}.restore-tmp"));
        fs::copy(&source, &tmp).map_err(io_err(format!("copying {}", source.display())))?;

        let mut moves: Vec<(PathBuf, PathBuf)> = Vec::new();
        let sides: &[&str] = if name == DB_FILE {
            &["", "-wal", "-shm", "-journal"]
        } else {
            &[""]
        };
        for suffix in sides {
            let live = target.with_file_name(format!("{name}{suffix}"));
            if live.exists() {
                let kept_as =
                    target.with_file_name(format!("{name}.before-restore-{stamp}{suffix}"));
                moves.push((live, kept_as));
            }
        }
        // Companions first, the main file last, so a failure part-way never
        // leaves a main file without its log.
        for (from, to) in moves.iter().skip(1).chain(moves.first()) {
            fs::rename(from, to).map_err(io_err(format!("keeping {}", from.display())))?;
            kept.push(to.clone());
        }
        fs::rename(&tmp, &target).map_err(io_err(format!("restoring {}", target.display())))?;
        restored.push(name.clone());
    }
    Ok(Restored { restored, kept })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _tmp: tempfile::TempDir,
        loc: DataLocations,
    }

    fn fixture() -> Fixture {
        let tmp = tempfile::tempdir().unwrap();
        let loc = DataLocations {
            data_dir: tmp.path().join("data"),
            config_dir: tmp.path().join("config"),
        };
        fs::create_dir_all(&loc.data_dir).unwrap();
        fs::create_dir_all(&loc.config_dir).unwrap();
        Fixture { _tmp: tmp, loc }
    }

    fn write_db(path: &Path, version: u32, value: &str) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch("CREATE TABLE IF NOT EXISTS settings (k TEXT, v TEXT)")
            .unwrap();
        conn.execute("DELETE FROM settings", []).unwrap();
        conn.execute("INSERT INTO settings VALUES ('k', ?1)", [value])
            .unwrap();
        conn.pragma_update(None, "user_version", version).unwrap();
    }

    fn read_value(path: &Path) -> String {
        Connection::open(path)
            .unwrap()
            .query_row("SELECT v FROM settings", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn a_fresh_install_has_nothing_to_snapshot() {
        let f = fixture();
        assert_eq!(create(&f.loc, "0.1.0", "0.2.0", "update").unwrap(), None);
        assert!(list(&f.loc).is_empty());
    }

    #[test]
    fn snapshot_then_restore_returns_the_old_state_and_keeps_the_new() {
        let f = fixture();
        let db = f.loc.data_dir.join(DB_FILE);
        let providers = f.loc.config_dir.join(PROVIDERS_FILE);
        write_db(&db, 1, "before");
        fs::write(&providers, r#"{"version":1,"providers":[]}"#).unwrap();

        let snap = create(&f.loc, "0.1.0", "0.2.0", "pre-update")
            .unwrap()
            .unwrap();
        assert_eq!(snap.manifest.db_schema_version, Some(1));
        assert_eq!(snap.manifest.files, [DB_FILE, PROVIDERS_FILE]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(f.loc.backups()).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "snapshots must be owner-only");
            let mode = fs::metadata(&snap.dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "a snapshot folder must be owner-only");
            for name in [DB_FILE, PROVIDERS_FILE, MANIFEST] {
                let mode = fs::metadata(snap.dir.join(name))
                    .unwrap()
                    .permissions()
                    .mode();
                assert_eq!(
                    mode & 0o777,
                    0o600,
                    "{name} in a snapshot must be owner-only"
                );
            }
        }

        // The "new version" changes the schema and the config.
        write_db(&db, 2, "after");
        fs::write(&providers, r#"{"version":2,"providers":[]}"#).unwrap();
        // ... and leaves a write-ahead log behind.
        fs::write(f.loc.data_dir.join("sky.db-wal"), b"stale wal").unwrap();

        let outcome = restore(&f.loc, &snap).unwrap();
        assert_eq!(outcome.restored, [DB_FILE, PROVIDERS_FILE]);
        assert_eq!(read_value(&db), "before");
        assert!(fs::read_to_string(&providers)
            .unwrap()
            .contains(r#""version":1"#));
        assert!(
            !f.loc.data_dir.join("sky.db-wal").exists(),
            "a stale WAL must not stay next to the restored database"
        );
        // Nothing was destroyed.
        let newer = outcome
            .kept
            .iter()
            .find(|p| {
                p.to_string_lossy().contains("sky.db.before-restore-")
                    && !p.to_string_lossy().ends_with("-wal")
            })
            .expect("the newer database is kept");
        assert_eq!(read_value(newer), "after");
        assert!(outcome
            .kept
            .iter()
            .any(|p| p.to_string_lossy().ends_with("-wal")));
    }

    #[test]
    fn a_snapshot_of_a_database_in_wal_mode_contains_the_latest_writes() {
        let f = fixture();
        let db = f.loc.data_dir.join(DB_FILE);
        let conn = Connection::open(&db).unwrap();
        conn.pragma_update(None, "journal_mode", "WAL").unwrap();
        conn.execute_batch(
            "CREATE TABLE settings (k TEXT, v TEXT); INSERT INTO settings VALUES ('k','wal-value')",
        )
        .unwrap();
        // The connection stays open: the write may exist only in the WAL.
        let snap = create(&f.loc, "0.1.0", "0.2.0", "x").unwrap().unwrap();
        assert_eq!(read_value(&snap.dir.join(DB_FILE)), "wal-value");
        drop(conn);
    }

    #[test]
    fn only_the_newest_snapshots_are_kept() {
        let f = fixture();
        write_db(&f.loc.data_dir.join(DB_FILE), 1, "v");
        for i in 0..5 {
            create(&f.loc, "0.1.0", &format!("0.2.{i}"), "x")
                .unwrap()
                .unwrap();
        }
        let ids: Vec<_> = list(&f.loc)
            .into_iter()
            .map(|s| s.manifest.to_version)
            .collect();
        assert_eq!(ids.len(), KEEP);
        assert_eq!(ids[0], "0.2.4", "newest first");
    }

    #[test]
    fn incomplete_or_foreign_folders_are_not_listed_or_restored() {
        let f = fixture();
        write_db(&f.loc.data_dir.join(DB_FILE), 1, "v");
        let snap = create(&f.loc, "0.1.0", "0.2.0", "x").unwrap().unwrap();
        let backups = f.loc.data_dir.join(BACKUP_DIR);
        fs::create_dir(backups.join("junk")).unwrap();
        fs::create_dir(backups.join("000000000001-a-to-b.partial")).unwrap();
        assert_eq!(list(&f.loc).len(), 1);
        assert!(find(&f.loc, "../etc").is_err());
        assert!(find(&f.loc, "junk").is_err());

        // A manifest that names a file outside the whitelist is refused.
        let mut tampered = snap.clone();
        tampered.manifest.files = vec!["../../evil".into()];
        assert!(matches!(
            restore(&f.loc, &tampered),
            Err(SnapshotError::Invalid(..))
        ));
    }

    #[test]
    fn a_database_that_cannot_be_copied_fails_the_snapshot_cleanly() {
        let f = fixture();
        fs::write(f.loc.data_dir.join(DB_FILE), b"this is not a database").unwrap();
        assert!(matches!(
            create(&f.loc, "0.1.0", "0.2.0", "x"),
            Err(SnapshotError::Database(_))
        ));
        let leftovers: Vec<_> = fs::read_dir(f.loc.data_dir.join(BACKUP_DIR))
            .unwrap()
            .collect();
        assert!(leftovers.is_empty(), "no partial snapshot may remain");
    }

    #[test]
    fn unsafe_version_labels_are_rejected() {
        let f = fixture();
        write_db(&f.loc.data_dir.join(DB_FILE), 1, "v");
        assert!(create(&f.loc, "../x", "0.2.0", "x").is_err());
        assert!(create(&f.loc, "0.1.0", "a/b", "x").is_err());
    }
}
