//! Removing chat history from the database copies that the update code keeps.
//!
//! Update snapshots (`backups/<id>/sky.db`) and the copies a rollback sets
//! aside (`sky.db.before-restore-<stamp>`) hold the user's conversations.
//! When the user deletes all history, those copies must not keep it.
//!
//! Snapshots are scrubbed, not deleted: their settings, permissions and
//! schema version stay, so a rollback still works and only the chats are
//! gone. Copies set aside by a rollback are not needed by Sky and are
//! deleted. See `docs/security/SECURITY_REVIEW.md` R-15.

use std::fs;
use std::io;
use std::path::Path;

use rusqlite::{Connection, OptionalExtension};

use crate::snapshot::{SnapshotError, BACKUP_DIR, DB_FILE};

/// Tables with conversation data, children first. Deleting from
/// `conversations` alone would cascade, but the copy may be of a schema
/// whose foreign keys are not enforced, so each table is emptied.
const CONVERSATION_TABLES: &[&str] = &[
    "message_images",
    "messages",
    "conversation_titles_fts",
    "conversations",
];

/// What [`purge_snapshot_databases`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct PurgeReport {
    /// Snapshot databases from which conversations were removed.
    pub scrubbed: usize,
    /// Files set aside by a rollback that were deleted.
    pub deleted: usize,
}

/// Removes every conversation from the update snapshots under
/// `data_dir/backups` and deletes the database copies a rollback set aside in
/// `data_dir`. Snapshots from before chat history existed are left as they
/// are. Stops at the first copy it cannot clean and reports it, so the
/// caller can tell the user that some history may remain.
pub fn purge_snapshot_databases(data_dir: &Path) -> Result<PurgeReport, SnapshotError> {
    let mut report = PurgeReport::default();
    let backups = data_dir.join(BACKUP_DIR);
    match fs::read_dir(&backups) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|e| io_error(&backups, e))?;
                let dir = entry.path();
                if !entry.file_type().map_err(|e| io_error(&dir, e))?.is_dir() {
                    continue;
                }
                let db = dir.join(DB_FILE);
                if db.is_file() && scrub(&db)? {
                    report.scrubbed += 1;
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_error(&backups, e)),
    }

    let prefix = format!("{DB_FILE}.before-restore-");
    match fs::read_dir(data_dir) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry.map_err(|e| io_error(data_dir, e))?;
                let name = entry.file_name();
                if name.to_string_lossy().starts_with(&prefix) {
                    let path = entry.path();
                    fs::remove_file(&path).map_err(|e| io_error(&path, e))?;
                    report.deleted += 1;
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(io_error(data_dir, e)),
    }
    Ok(report)
}

/// Empties the conversation tables of one database copy, rebuilds its
/// full-text indexes (deleted words would otherwise stay in their segments)
/// and rewrites the file with `secure_delete` on. Returns `false` if the copy
/// has no conversations table.
fn scrub(db: &Path) -> Result<bool, SnapshotError> {
    let fail = |e: rusqlite::Error| SnapshotError::Database(format!("{}: {e}", db.display()));
    let mut conn = Connection::open(db).map_err(fail)?;
    if !table_exists(&conn, "conversations").map_err(fail)? {
        return Ok(false);
    }
    conn.pragma_update(None, "secure_delete", true)
        .map_err(fail)?;
    let tx = conn.transaction().map_err(fail)?;
    for table in CONVERSATION_TABLES {
        if table_exists(&tx, table).map_err(fail)? {
            tx.execute_batch(&format!("DELETE FROM \"{table}\";"))
                .map_err(fail)?;
        }
    }
    tx.commit().map_err(fail)?;
    for table in fts5_tables(&conn).map_err(fail)? {
        let quoted = table.replace('"', "\"\"");
        conn.execute_batch(&format!(
            "INSERT INTO \"{quoted}\"(\"{quoted}\") VALUES('rebuild');"
        ))
        .map_err(fail)?;
    }
    conn.execute_batch("VACUUM;").map_err(fail)?;
    Ok(true)
}

fn table_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1",
        [name],
        |_| Ok(()),
    )
    .optional()
    .map(|row| row.is_some())
}

fn fts5_tables(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT name FROM sqlite_master \
         WHERE type = 'table' AND lower(sql) LIKE 'create virtual table%using fts5%'",
    )?;
    let names = stmt.query_map([], |r| r.get::<_, String>(0))?;
    names.collect()
}

fn io_error(path: &Path, source: io::Error) -> SnapshotError {
    SnapshotError::Io {
        context: format!("cleaning {}", path.display()),
        source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_data_folder_is_nothing_to_do() {
        let dir = tempfile::tempdir().unwrap();
        let report = purge_snapshot_databases(&dir.path().join("nope")).unwrap();
        assert_eq!(report, PurgeReport::default());
    }

    #[test]
    fn snapshots_without_chat_tables_are_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let snap = dir.path().join(BACKUP_DIR).join("1-0.1.0-to-0.2.0");
        fs::create_dir_all(&snap).unwrap();
        let db = snap.join(DB_FILE);
        Connection::open(&db)
            .unwrap()
            .execute_batch("CREATE TABLE settings (k TEXT); INSERT INTO settings VALUES ('x');")
            .unwrap();
        let before = fs::read(&db).unwrap();
        let report = purge_snapshot_databases(dir.path()).unwrap();
        assert_eq!(report.scrubbed, 0);
        assert_eq!(fs::read(&db).unwrap(), before);
    }

    #[test]
    fn copies_set_aside_by_a_rollback_are_deleted_and_others_kept() {
        let dir = tempfile::tempdir().unwrap();
        for name in [
            "sky.db.before-restore-17",
            "sky.db.before-restore-17-wal",
            "sky.db",
            "sky.log",
        ] {
            fs::write(dir.path().join(name), "x").unwrap();
        }
        let report = purge_snapshot_databases(dir.path()).unwrap();
        assert_eq!(report.deleted, 2);
        assert!(dir.path().join("sky.db").exists());
        assert!(dir.path().join("sky.log").exists());
        assert!(!dir.path().join("sky.db.before-restore-17").exists());
    }
}
