//! A generic, recovering SQLite opener for other Sky data stores.
//!
//! The settings [`Store`](crate::Store) and other stores (for example the
//! memory engine) share one set of rules for opening a database file:
//! versioned migrations, a read-only fallback for files written by a newer
//! Sky, moving a corrupt file aside, and an in-memory last resort. This module
//! exposes that machinery for a store with its own file and migration list.

use std::path::{Path, PathBuf};

use rusqlite::Connection;

use crate::db;

/// A usable connection and what happened while opening it.
pub struct Database {
    pub conn: Connection,
    /// Set when the file was written by a newer Sky and must not be written.
    pub read_only: Option<String>,
    /// Problems worth showing to the user.
    pub warnings: Vec<String>,
    /// Where an unusable file was moved to; a fresh database was created in
    /// its place. Callers may restore a backup into the new file.
    pub moved_aside: Option<PathBuf>,
    /// True when nothing can be persisted this session (memory-only fallback).
    pub volatile: bool,
}

/// Opens (creating and migrating if needed) the database at `path`.
///
/// `migrations[i]` upgrades the schema from version `i` to `i + 1`; never edit
/// a shipped script. `label` names the data in warnings ("memory", …). This
/// never fails: see the crate documentation for the fallbacks.
pub fn open_database(path: &Path, migrations: &[&str], label: &str) -> Database {
    let o = db::open_with(path, migrations, label);
    Database {
        conn: o.conn,
        read_only: o.read_only,
        warnings: o.warnings,
        moved_aside: o.moved_aside,
        volatile: o.volatile,
    }
}

/// A migrated in-memory database (nothing is persisted).
pub fn open_memory_database(migrations: &[&str]) -> rusqlite::Result<Connection> {
    let mut conn = Connection::open_in_memory()?;
    db::migrate(&mut conn, migrations)?;
    Ok(conn)
}

/// Applies the migrations after the stored `user_version`, each in its own
/// transaction together with the version bump.
pub fn migrate(conn: &mut Connection, migrations: &[&str]) -> rusqlite::Result<()> {
    db::migrate(conn, migrations)
}

/// Current unix time in seconds.
pub fn now_secs() -> i64 {
    db::now_secs()
}
