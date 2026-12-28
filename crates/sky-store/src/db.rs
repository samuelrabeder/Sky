//! Opening, migrating and recovering the SQLite file.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};

/// Ordered migration scripts. Entry `i` upgrades the schema from version `i`
/// to `i + 1`. Never edit a shipped script; append a new one.
pub(crate) const MIGRATIONS: &[&str] = &[
    // 1: settings plus tables reserved for later chapters.
    "
    CREATE TABLE settings (
        key        TEXT PRIMARY KEY NOT NULL,
        value      TEXT NOT NULL,      -- JSON
        updated_at INTEGER NOT NULL    -- unix seconds
    );
    -- Reserved for the permission model (chapter 11). Unused; the columns
    -- may change before then.
    CREATE TABLE permission_policy (
        id         INTEGER PRIMARY KEY,
        scope      TEXT NOT NULL,
        action     TEXT NOT NULL,
        decision   TEXT NOT NULL,
        created_at INTEGER NOT NULL,
        UNIQUE (scope, action)
    );
    -- Reserved for remembered consent to send data to a provider. Unused.
    CREATE TABLE provider_consent (
        provider_id TEXT PRIMARY KEY NOT NULL,
        granted     INTEGER NOT NULL,
        updated_at  INTEGER NOT NULL
    );
    ",
    // 2: the permission system (chapter 11). The reserved table from
    // version 1 was never written, so it is replaced rather than altered.
    "
    DROP TABLE permission_policy;
    CREATE TABLE permission_policy (
        capability TEXT NOT NULL,
        scope      TEXT NOT NULL,
        mode       TEXT NOT NULL,
        created_at INTEGER NOT NULL,   -- unix seconds
        PRIMARY KEY (capability, scope)
    );
    -- Decisions only: never the content of a request.
    CREATE TABLE permission_audit (
        id         INTEGER PRIMARY KEY,
        at_ms      INTEGER NOT NULL,
        capability TEXT NOT NULL,
        scope      TEXT NOT NULL,
        source     TEXT NOT NULL,
        tainted    INTEGER NOT NULL,
        allowed    INTEGER NOT NULL,
        reason     TEXT NOT NULL
    );
    ",
    // 3: conversation history (chapter 07, ADR 0013). Messages form a tree
    // per conversation (`parent_id`); `active_leaf_id` picks the branch on
    // screen. Times are unix milliseconds.
    "
    CREATE TABLE conversations (
        id             TEXT PRIMARY KEY NOT NULL,
        title          TEXT NOT NULL DEFAULT '',
        title_source   TEXT NOT NULL DEFAULT 'none'
                       CHECK (title_source IN ('none', 'auto', 'user')),
        provider_id    TEXT,
        model          TEXT,
        system_prompt  TEXT,
        summary        TEXT,             -- JSON written by the UI, opaque here
        active_leaf_id TEXT,             -- a message of this conversation (checked in code)
        pinned         INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
        created_at     INTEGER NOT NULL,
        updated_at     INTEGER NOT NULL
    );
    CREATE INDEX conversations_updated ON conversations (updated_at DESC);

    -- `seq` is an explicit INTEGER PRIMARY KEY so the rowid the search index
    -- refers to never changes (VACUUM may renumber implicit rowids). `id` is
    -- the public identifier.
    CREATE TABLE messages (
        seq             INTEGER PRIMARY KEY,
        id              TEXT NOT NULL UNIQUE,
        conversation_id TEXT NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
        -- No ON DELETE CASCADE here: a long reply chain would cascade one
        -- level per message and hit SQLite's trigger depth limit (1000).
        -- Messages leave only with their conversation, all in one statement.
        parent_id       TEXT REFERENCES messages (id),
        role            TEXT NOT NULL CHECK (role IN ('system', 'user', 'assistant')),
        content         TEXT NOT NULL,
        reasoning       TEXT,
        files           TEXT,            -- JSON array of {name, bytes}
        status          TEXT NOT NULL
                        CHECK (status IN ('complete', 'streaming', 'cancelled', 'error', 'interrupted')),
        error           TEXT,
        provider_id     TEXT,
        model           TEXT,
        usage           TEXT,            -- JSON, opaque here
        created_at      INTEGER NOT NULL,
        updated_at      INTEGER NOT NULL
    );
    CREATE INDEX messages_conversation ON messages (conversation_id, created_at);
    CREATE INDEX messages_parent ON messages (parent_id);
    CREATE INDEX messages_streaming ON messages (status) WHERE status = 'streaming';

    CREATE TABLE message_images (
        message_id TEXT NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
        idx        INTEGER NOT NULL,
        mime_type  TEXT NOT NULL,
        data       BLOB NOT NULL,        -- decoded image bytes
        thumb      TEXT,                 -- data URL, at most 64 KiB
        PRIMARY KEY (message_id, idx)
    );

    -- Full-text search. The message index reads its text through a view that
    -- blanks the two characters search snippets use as match delimiters, so
    -- a snippet's delimiters are always Sky's own. The triggers must index
    -- exactly what the view returns. A message is indexed only while it is
    -- not `streaming`: partial text saved every few seconds is not
    -- re-indexed each time, and the final text is indexed once the status
    -- leaves `streaming`.
    CREATE VIEW messages_search_source AS
        SELECT seq, replace(replace(content, char(1), ' '), char(2), ' ') AS content
        FROM messages WHERE status <> 'streaming';
    CREATE VIRTUAL TABLE messages_fts USING fts5(
        content,
        content = 'messages_search_source',
        content_rowid = 'seq',
        tokenize = 'unicode61 remove_diacritics 2'
    );
    CREATE TRIGGER messages_fts_insert AFTER INSERT ON messages
    WHEN new.status <> 'streaming' BEGIN
        INSERT INTO messages_fts (rowid, content)
        VALUES (new.seq, replace(replace(new.content, char(1), ' '), char(2), ' '));
    END;
    CREATE TRIGGER messages_fts_delete AFTER DELETE ON messages
    WHEN old.status <> 'streaming' BEGIN
        INSERT INTO messages_fts (messages_fts, rowid, content)
        VALUES ('delete', old.seq, replace(replace(old.content, char(1), ' '), char(2), ' '));
    END;
    -- Re-indexes when the status leaves (or enters) `streaming`, or when the
    -- text of an indexed message changes; streaming updates do nothing.
    CREATE TRIGGER messages_fts_update AFTER UPDATE OF content, status ON messages
    WHEN (old.status <> 'streaming' OR new.status <> 'streaming')
     AND (old.content IS NOT new.content
          OR (old.status = 'streaming') <> (new.status = 'streaming'))
    BEGIN
        INSERT INTO messages_fts (messages_fts, rowid, content)
        SELECT 'delete', old.seq, replace(replace(old.content, char(1), ' '), char(2), ' ')
        WHERE old.status <> 'streaming';
        INSERT INTO messages_fts (rowid, content)
        SELECT new.seq, replace(replace(new.content, char(1), ' '), char(2), ' ')
        WHERE new.status <> 'streaming';
    END;

    -- Titles are short, so their index keeps its own copy.
    CREATE VIRTUAL TABLE conversation_titles_fts USING fts5(
        conversation_id UNINDEXED,
        title,
        tokenize = 'unicode61 remove_diacritics 2'
    );
    CREATE TRIGGER conversation_titles_fts_insert AFTER INSERT ON conversations BEGIN
        INSERT INTO conversation_titles_fts (conversation_id, title)
        VALUES (new.id, replace(replace(new.title, char(1), ' '), char(2), ' '));
    END;
    CREATE TRIGGER conversation_titles_fts_update AFTER UPDATE OF title ON conversations BEGIN
        DELETE FROM conversation_titles_fts WHERE conversation_id = old.id;
        INSERT INTO conversation_titles_fts (conversation_id, title)
        VALUES (new.id, replace(replace(new.title, char(1), ' '), char(2), ' '));
    END;
    CREATE TRIGGER conversation_titles_fts_delete AFTER DELETE ON conversations BEGIN
        DELETE FROM conversation_titles_fts WHERE conversation_id = old.id;
    END;
    ",
    // 4: projects, named groups of conversations.
    "
    CREATE TABLE projects (
        id           TEXT PRIMARY KEY NOT NULL,
        name         TEXT NOT NULL,
        instructions TEXT NOT NULL DEFAULT '',
        folder       TEXT,               -- absolute path; grants no access
        created_at   INTEGER NOT NULL,   -- unix milliseconds
        updated_at   INTEGER NOT NULL
    );
    ALTER TABLE conversations
        ADD COLUMN project_id TEXT REFERENCES projects (id) ON DELETE SET NULL;
    CREATE INDEX conversations_project ON conversations (project_id)
        WHERE project_id IS NOT NULL;
    ",
    // 5: token counts per quarter hour, provider and model, and the user's
    // monthly limits. No conversation is referenced.
    "
    CREATE TABLE usage (
        bucket            INTEGER NOT NULL,   -- unix seconds, multiple of 900
        provider_id       TEXT NOT NULL,
        model_id          TEXT NOT NULL,
        requests          INTEGER NOT NULL,
        uncounted         INTEGER NOT NULL,   -- requests without token counts
        prompt_tokens     INTEGER NOT NULL,
        completion_tokens INTEGER NOT NULL,
        cached_tokens     INTEGER NOT NULL,
        reasoning_tokens  INTEGER NOT NULL,
        cost_micros       INTEGER,            -- NULL: never reported
        PRIMARY KEY (bucket, provider_id, model_id)
    ) WITHOUT ROWID;
    CREATE TABLE usage_limit (
        provider_id    TEXT PRIMARY KEY NOT NULL,
        monthly_tokens INTEGER NOT NULL CHECK (monthly_tokens > 0)
    ) WITHOUT ROWID;
    ",
];

/// Highest schema version this build understands.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

const BUSY_TIMEOUT: Duration = Duration::from_secs(3);

/// A usable connection and what to tell the user about how it came to be.
pub(crate) struct Opened {
    pub(crate) conn: Connection,
    /// Set when the database must not be written this session.
    pub(crate) read_only: Option<String>,
    /// Set when the connection is the in-memory fallback: settings still
    /// change for the session, but conversation history is refused rather
    /// than kept in RAM and silently lost.
    pub(crate) history_unavailable: Option<String>,
    pub(crate) warnings: Vec<String>,
    /// Where an unusable file was moved to, when it was replaced by a new one.
    pub(crate) moved_aside: Option<PathBuf>,
    /// True when the data lives in memory only (nothing can be persisted).
    pub(crate) volatile: bool,
}

pub(crate) fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

pub(crate) fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or_default()
}

/// Settings every connection needs: a busy timeout, enforced foreign keys
/// (SQLite leaves them off per connection unless asked; the conversation
/// tables rely on `ON DELETE CASCADE`) and `secure_delete`, so the pages of
/// deleted conversations are overwritten with zeros instead of lingering in
/// the file (see ADR 0013 for what this does not cover).
fn configure(conn: &Connection) -> rusqlite::Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "secure_delete", true)
}

/// Opens the database at `path`, falling back as far as needed so that the
/// caller always gets a connection:
///
/// 1. a healthy file is migrated and used;
/// 2. a file from a newer Sky is opened read-only and never written;
/// 3. a file that is not a database, or fails its integrity check, is renamed
///    to `<name>.invalid-<unix time>` and replaced by a fresh one;
/// 4. if even that is impossible (or a migration fails), an in-memory
///    database with defaults is used and the cause is reported.
pub(crate) fn open(path: &Path) -> Opened {
    open_with(path, MIGRATIONS, "settings")
}

/// [`open`] for another database file with its own migration list. `label`
/// names the data in user-facing warnings ("settings", "memory", …).
pub(crate) fn open_with(path: &Path, migrations: &[&str], label: &str) -> Opened {
    let schema_version = migrations.len();
    let mut warnings = Vec::new();
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        if let Err(e) = std::fs::create_dir_all(dir) {
            return in_memory(
                warnings,
                format!("could not create {} ({e})", dir.display()),
                migrations,
                label,
            );
        }
        restrict_to_owner(dir, 0o700);
    }
    match try_open(path, migrations) {
        Ok(Attempt::Ready(conn)) => Opened {
            conn,
            read_only: None,
            history_unavailable: None,
            warnings,
            moved_aside: None,
            volatile: false,
        },
        Ok(Attempt::Newer { version, conn }) => {
            let reason = format!(
                "{} was written by a newer Sky (schema version {version}, this build knows {schema_version})",
                path.display()
            );
            warnings.push(format!(
                "{reason}; {label} is read-only and will not be changed."
            ));
            Opened {
                conn,
                read_only: Some(reason),
                history_unavailable: None,
                warnings,
                moved_aside: None,
                volatile: false,
            }
        }
        Err(Failure::Unusable(why)) => recover(path, &why, warnings, migrations, label),
        Err(Failure::Other(why)) => in_memory(
            warnings,
            format!("{} could not be used ({why})", path.display()),
            migrations,
            label,
        ),
    }
}

fn recover(
    path: &Path,
    why: &str,
    mut warnings: Vec<String>,
    migrations: &[&str],
    label: &str,
) -> Opened {
    let backup = match move_aside(path) {
        Ok(backup) => backup,
        Err(e) => {
            return in_memory(
                warnings,
                format!(
                    "{} is not usable ({why}) and could not be moved aside ({e})",
                    path.display()
                ),
                migrations,
                label,
            )
        }
    };
    warnings.push(format!(
        "The {label} database was not usable ({why}). It was moved to {} and a new one was created.",
        backup.display()
    ));
    match try_open(path, migrations) {
        Ok(Attempt::Ready(conn)) => Opened {
            conn,
            read_only: None,
            history_unavailable: None,
            warnings,
            moved_aside: Some(backup),
            volatile: false,
        },
        Ok(Attempt::Newer { .. }) => in_memory(
            warnings,
            format!("a new {label} database reported a newer version"),
            migrations,
            label,
        ),
        Err(Failure::Unusable(e) | Failure::Other(e)) => in_memory(
            warnings,
            format!("a new {label} database could not be created ({e})"),
            migrations,
            label,
        ),
    }
}

fn in_memory(mut warnings: Vec<String>, why: String, migrations: &[&str], label: &str) -> Opened {
    let mut capitalised = label.to_string();
    if let Some(first) = capitalised.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    warnings.push(if label == "settings" {
        format!(
            "Settings and chat history cannot be saved this session: {why}. Defaults are used, \
             setting changes will be lost when Sky closes, and chats are not added to the history."
        )
    } else {
        format!(
            "{capitalised} cannot be saved this session: {why}. Defaults are used and changes will be lost when Sky closes."
        )
    });
    let mut conn = Connection::open_in_memory().expect("an in-memory SQLite database can open");
    migrate(&mut conn, migrations).expect("built-in migrations apply to an empty database");
    Opened {
        conn,
        read_only: None,
        history_unavailable: Some(why),
        warnings,
        moved_aside: None,
        volatile: true,
    }
}

/// A migrated in-memory database.
pub(crate) fn open_memory() -> rusqlite::Result<Connection> {
    let mut conn = Connection::open_in_memory()?;
    configure(&conn)?;
    migrate(&mut conn, MIGRATIONS)?;
    Ok(conn)
}

enum Attempt {
    Ready(Connection),
    Newer { version: u32, conn: Connection },
}

enum Failure {
    /// The file is there but is not a healthy database.
    Unusable(String),
    /// Something else went wrong (for example a failed migration); the file
    /// itself may be fine and must be left alone.
    Other(String),
}

/// Maps a SQLite error to a [`Failure`]. Only "this is not a database" and
/// "this database is corrupt" justify moving the file aside; busy, locked,
/// unable to open, I/O, full disk, out of memory, read-only and everything
/// else leave the file untouched.
fn classify(e: &rusqlite::Error) -> Failure {
    match e {
        rusqlite::Error::SqliteFailure(err, _)
            if matches!(
                err.code,
                rusqlite::ErrorCode::NotADatabase | rusqlite::ErrorCode::DatabaseCorrupt
            ) =>
        {
            Failure::Unusable(e.to_string())
        }
        _ => Failure::Other(e.to_string()),
    }
}

fn read_version(conn: &Connection) -> Result<u32, Failure> {
    conn.query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(|e| classify(&e))
}

fn try_open(path: &Path, migrations: &[&str]) -> Result<Attempt, Failure> {
    // Look at the version through a read-only connection first, so a file
    // from a newer Sky is never opened for writing or checked in a way that
    // could touch it.
    if path.exists() {
        let ro = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(|e| classify(&e))?;
        configure(&ro).map_err(|e| Failure::Other(e.to_string()))?;
        let version = read_version(&ro)?;
        if version as usize > migrations.len() {
            return Ok(Attempt::Newer { version, conn: ro });
        }
    }
    let mut conn = Connection::open(path).map_err(|e| classify(&e))?;
    configure(&conn).map_err(|e| Failure::Other(e.to_string()))?;
    // The full integrity check reads every index and grows with the
    // history, so it runs only before a migration changes the schema (and
    // on a new, empty file, where it is free). Ordinary starts use
    // `quick_check`, which still finds damaged pages and records but skips
    // the index-to-table comparison.
    let version = read_version(&conn)?;
    let check = if (version as usize) < migrations.len() {
        "PRAGMA integrity_check"
    } else {
        "PRAGMA quick_check"
    };
    let integrity: String = conn
        .query_row(check, [], |r| r.get(0))
        .map_err(|e| classify(&e))?;
    if integrity != "ok" {
        return Err(Failure::Unusable(format!(
            "integrity check failed: {integrity}"
        )));
    }
    // Existing user data is about to change shape: keep a copy first, so an
    // upgrade that goes wrong (or a later rollback to the previous Sky) can
    // return to the exact pre-upgrade state.
    let stored = read_version(&conn)?;
    if stored > 0 && (stored as usize) < migrations.len() {
        backup_before_migration(&conn, path, stored).map_err(|e| {
            Failure::Other(format!(
                "could not back up the database before upgrading it ({e}); it was left unchanged"
            ))
        })?;
    }
    migrate(&mut conn, migrations).map_err(|e| Failure::Other(format!("migration failed: {e}")))?;
    // Journal files SQLite creates later copy the database file's mode.
    restrict_to_owner(path, 0o600);
    Ok(Attempt::Ready(conn))
}

/// Makes a file or directory readable by its owner only. The database holds
/// the permission audit log and the system prompt; other accounts on the
/// machine must not read it. Best effort: a failure leaves the default mode.
/// On Windows and macOS the per-user application data folders are already
/// private to the user.
#[cfg(unix)]
pub(crate) fn restrict_to_owner(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    if let Err(e) = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)) {
        eprintln!("sky: could not restrict access to {}: {e}", path.display());
    }
}

#[cfg(not(unix))]
pub(crate) fn restrict_to_owner(_path: &Path, _mode: u32) {}

/// Path of the copy made before migrating from schema `from_version`:
/// `<name>.pre-v<from_version>.bak`. One copy per source version, so the
/// backups never grow without bound.
pub fn pre_migration_backup_path(db_path: &Path, from_version: u32) -> PathBuf {
    let name = db_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sky.db".into());
    db_path.with_file_name(format!("{name}.pre-v{from_version}.bak"))
}

/// Deletes the copies of the database that Sky itself made next to it:
/// pre-migration backups (`<name>.pre-v<N>.bak`, also unfinished
/// `.bak.partial` files) and databases moved aside because they could not
/// be opened (`<name>.invalid-<stamp>` and their journal files). They hold
/// the same conversations as the live file, so deleting all history must
/// remove them too (SECURITY_REVIEW R-15). Returns how many files were
/// deleted; stops at the first file it cannot delete.
pub fn purge_database_copies(db_path: &Path) -> std::io::Result<usize> {
    let name = db_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sky.db".into());
    let dir = match db_path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    let backup_prefix = format!("{name}.pre-v");
    let invalid_prefix = format!("{name}.invalid-");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e),
    };
    let mut deleted = 0;
    for entry in entries {
        let entry = entry?;
        let file = entry.file_name().to_string_lossy().into_owned();
        let is_backup = file.starts_with(&backup_prefix)
            && (file.ends_with(".bak") || file.ends_with(".bak.partial"));
        if !(is_backup || file.starts_with(&invalid_prefix)) {
            continue;
        }
        if !entry.file_type()?.is_file() {
            continue;
        }
        std::fs::remove_file(entry.path())?;
        deleted += 1;
    }
    Ok(deleted)
}

/// Writes a consistent copy of the live database (`VACUUM INTO` also folds in
/// any write-ahead log) next to it, replacing an older copy for the same
/// schema version.
fn backup_before_migration(
    conn: &Connection,
    path: &Path,
    from_version: u32,
) -> Result<(), String> {
    let target = pre_migration_backup_path(path, from_version);
    let partial = target.with_extension("bak.partial");
    let _ = std::fs::remove_file(&partial);
    let sql = format!(
        "VACUUM INTO '{}'",
        partial.to_string_lossy().replace('\'', "''")
    );
    conn.execute_batch(&sql).map_err(|e| e.to_string())?;
    // The copy holds the same data as the database: owner-only, like it.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o600)).map_err(
            |e| {
                let _ = std::fs::remove_file(&partial);
                e.to_string()
            },
        )?;
    }
    std::fs::rename(&partial, &target).map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        e.to_string()
    })
}

/// Applies every migration after the stored `user_version`, each in its own
/// transaction together with the version bump.
pub(crate) fn migrate(conn: &mut Connection, migrations: &[&str]) -> rusqlite::Result<()> {
    let current: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    for (index, sql) in migrations.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(
            None,
            "user_version",
            u32::try_from(index + 1).unwrap_or(u32::MAX),
        )?;
        tx.commit()?;
    }
    Ok(())
}

/// Renames the database (and any journal files next to it) to
/// `<name>.invalid-<unix time>`. Nothing is deleted. The side files move
/// first and the main file last, so a failure part-way never leaves a main
/// file without its journal; renames already done are rolled back on error.
fn move_aside(path: &Path) -> std::io::Result<PathBuf> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "sky.db".into());
    let stamp = now_secs();
    let mut backup = path.with_file_name(format!("{name}.invalid-{stamp}"));
    let mut n = 1;
    while backup.exists() {
        backup = path.with_file_name(format!("{name}.invalid-{stamp}-{n}"));
        n += 1;
    }
    let backup_name = backup
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut plan: Vec<(PathBuf, PathBuf)> = Vec::new();
    for suffix in ["-journal", "-wal", "-shm"] {
        let side = path.with_file_name(format!("{name}{suffix}"));
        if side.exists() {
            plan.push((side, path.with_file_name(format!("{backup_name}{suffix}"))));
        }
    }
    if path.exists() {
        plan.push((path.to_path_buf(), backup.clone()));
    }
    rename_all(&plan, |from, to| std::fs::rename(from, to))?;
    Ok(backup)
}

/// Performs the renames in order; on the first failure, undoes the ones that
/// succeeded (best effort) and returns the error.
fn rename_all(
    plan: &[(PathBuf, PathBuf)],
    rename: impl Fn(&Path, &Path) -> std::io::Result<()>,
) -> std::io::Result<()> {
    for (i, (from, to)) in plan.iter().enumerate() {
        if let Err(e) = rename(from, to) {
            for (from, to) in plan[..i].iter().rev() {
                let _ = std::fs::rename(to, from);
            }
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn purge_database_copies_removes_only_sky_copies() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sky.db");
        for f in [
            "sky.db",
            "sky.db-wal",
            "sky.db.pre-v1.bak",
            "sky.db.pre-v2.bak.partial",
            "sky.db.invalid-1797703302",
            "sky.db.invalid-1797703302-wal",
            "other.db.pre-v1.bak",
            "sky.db.pre-v1.bak.txt",
            "notes.txt",
        ] {
            std::fs::write(dir.path().join(f), b"x").unwrap();
        }
        std::fs::create_dir(dir.path().join("sky.db.invalid-dir")).unwrap();
        assert_eq!(purge_database_copies(&db).unwrap(), 4);
        let mut left: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        left.sort();
        assert_eq!(
            left,
            [
                "notes.txt",
                "other.db.pre-v1.bak",
                "sky.db",
                "sky.db-wal",
                "sky.db.invalid-dir",
                "sky.db.pre-v1.bak.txt"
            ]
        );
        // A missing directory is not an error.
        assert_eq!(
            purge_database_copies(&dir.path().join("gone").join("sky.db")).unwrap(),
            0
        );
    }

    use super::*;

    fn version(conn: &Connection) -> u32 {
        conn.query_row("PRAGMA user_version", [], |r| r.get(0))
            .unwrap()
    }

    fn tables(conn: &Connection) -> Vec<String> {
        let mut stmt = conn
            .prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")
            .unwrap();
        stmt.query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    }

    #[test]
    fn migrations_create_the_expected_tables() {
        let conn = open_memory().unwrap();
        assert_eq!(version(&conn), SCHEMA_VERSION);
        assert_eq!(SCHEMA_VERSION, 5);
        let tables = tables(&conn);
        for name in [
            "settings",
            "permission_policy",
            "permission_audit",
            "provider_consent",
            "conversations",
            "messages",
            "message_images",
            "messages_fts",
            "conversation_titles_fts",
            "projects",
        ] {
            assert!(tables.iter().any(|t| t == name), "{name} in {tables:?}");
        }
    }

    #[test]
    fn the_bundled_sqlite_has_fts5() {
        let conn = open_memory().unwrap();
        let fts5: bool = conn
            .query_row("SELECT sqlite_compileoption_used('ENABLE_FTS5')", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(fts5, "conversation search needs FTS5");
    }

    #[test]
    fn foreign_keys_are_enforced_on_every_connection() {
        let fk = |conn: &Connection| -> bool {
            conn.query_row("PRAGMA foreign_keys", [], |r| r.get(0))
                .unwrap()
        };
        assert!(fk(&open_memory().unwrap()));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        assert!(fk(&open(&path).conn));
        // Reopening an existing file goes through the version check first.
        assert!(fk(&open(&path).conn));
    }

    /// Writes a database at schema version `at` with a row in a table that
    /// version already has, as an older Sky would have left it.
    fn fixture(path: &Path, at: usize) {
        let mut conn = Connection::open(path).unwrap();
        migrate(&mut conn, &MIGRATIONS[..at]).unwrap();
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES ('theme', '\"dark\"', 1)",
            [],
        )
        .unwrap();
        if at >= 2 {
            conn.execute(
                "INSERT INTO permission_audit (at_ms, capability, scope, source, tainted, allowed, reason)
                 VALUES (1, 'c', 's', 'user', 0, 1, 'r')",
                [],
            )
            .unwrap();
        }
    }

    #[test]
    fn version_three_chats_are_in_no_project_after_the_migration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        fixture(&path, 3);
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute(
                "INSERT INTO conversations (id, title, created_at, updated_at) VALUES ('c', 'Old', 1, 1)",
                [],
            )
            .unwrap();
        }
        let opened = open(&path);
        assert_eq!(version(&opened.conn), SCHEMA_VERSION);
        let (title, project): (String, Option<String>) = opened
            .conn
            .query_row(
                "SELECT title, project_id FROM conversations WHERE id = 'c'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!((title.as_str(), project), ("Old", None));
    }

    #[test]
    fn version_one_and_two_files_migrate_to_conversations_and_keep_their_data() {
        for at in [1, 2] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("sky.db");
            fixture(&path, at);
            let opened = open(&path);
            assert!(opened.read_only.is_none());
            assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
            let conn = opened.conn;
            assert_eq!(version(&conn), SCHEMA_VERSION, "from v{at}");
            let theme: String = conn
                .query_row("SELECT value FROM settings WHERE key = 'theme'", [], |r| {
                    r.get(0)
                })
                .unwrap();
            assert_eq!(theme, "\"dark\"");
            let audit: i64 = conn
                .query_row("SELECT COUNT(*) FROM permission_audit", [], |r| r.get(0))
                .unwrap();
            assert_eq!(audit, i64::from(at >= 2));
            conn.execute(
                "INSERT INTO conversations (id, created_at, updated_at) VALUES ('c', 1, 1)",
                [],
            )
            .unwrap();
            assert_eq!(
                conn.query_row("SELECT title_source FROM conversations", [], |r| r
                    .get::<_, String>(0))
                    .unwrap(),
                "none"
            );
        }
    }

    #[test]
    fn migrations_are_idempotent_and_resume_from_the_stored_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        let steps = [
            "CREATE TABLE a (x)",
            "CREATE TABLE b (x)",
            "CREATE TABLE c (x)",
        ];
        migrate(&mut conn, &steps[..2]).unwrap();
        assert_eq!(version(&conn), 2);
        migrate(&mut conn, &steps[..2]).unwrap();
        migrate(&mut conn, &steps).unwrap();
        assert_eq!(version(&conn), 3);
        assert_eq!(tables(&conn), ["a", "b", "c"]);
    }

    #[test]
    fn a_failing_migration_rolls_back_and_keeps_the_old_version() {
        let mut conn = Connection::open_in_memory().unwrap();
        let steps = [
            "CREATE TABLE a (x)",
            "CREATE TABLE b (x); INSERT INTO missing VALUES (1)",
        ];
        assert!(migrate(&mut conn, &steps).is_err());
        assert_eq!(version(&conn), 1);
        assert_eq!(
            tables(&conn),
            ["a"],
            "half-applied migration must not remain"
        );
    }

    #[test]
    fn upgrading_existing_data_first_writes_a_restorable_backup() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sky.db");
        {
            let mut conn = Connection::open(&db).unwrap();
            migrate(&mut conn, &["CREATE TABLE a (x)"]).unwrap();
            conn.execute("INSERT INTO a VALUES (7)", []).unwrap();
        }
        let steps = ["CREATE TABLE a (x)", "ALTER TABLE a ADD COLUMN y"];
        let Ok(Attempt::Ready(conn)) = try_open(&db, &steps) else {
            panic!("upgrade should succeed");
        };
        assert_eq!(version(&conn), 2);
        let backup = pre_migration_backup_path(&db, 1);
        assert!(backup.exists(), "backup {backup:?} missing");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&backup).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "backup must be owner-only");
        }
        let old = Connection::open(&backup).unwrap();
        assert_eq!(version(&old), 1, "backup keeps the old schema version");
        let x: i64 = old.query_row("SELECT x FROM a", [], |r| r.get(0)).unwrap();
        assert_eq!(x, 7);
        let cols: i64 = old
            .query_row("SELECT count(*) FROM pragma_table_info('a')", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(cols, 1, "backup predates the migration");
    }

    #[test]
    fn fresh_and_current_databases_are_not_backed_up() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sky.db");
        let steps = ["CREATE TABLE a (x)"];
        assert!(matches!(try_open(&db, &steps), Ok(Attempt::Ready(_))));
        assert!(matches!(try_open(&db, &steps), Ok(Attempt::Ready(_))));
        let leftovers: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".bak"))
            .collect();
        assert!(leftovers.is_empty(), "unexpected backups: {leftovers:?}");
    }

    #[test]
    fn a_failed_backup_leaves_the_database_unmigrated() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sky.db");
        {
            let mut conn = Connection::open(&db).unwrap();
            migrate(&mut conn, &["CREATE TABLE a (x)"]).unwrap();
        }
        // A directory where the backup file must go makes the rename fail.
        std::fs::create_dir(pre_migration_backup_path(&db, 1)).unwrap();
        let steps = ["CREATE TABLE a (x)", "CREATE TABLE b (x)"];
        assert!(matches!(try_open(&db, &steps), Err(Failure::Other(_))));
        let conn = Connection::open(&db).unwrap();
        assert_eq!(version(&conn), 1);
        assert!(!dir.path().join("sky.db.pre-v1.bak.partial").exists());
    }

    #[test]
    fn move_aside_keeps_every_file_and_picks_unique_names() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sky.db");
        std::fs::write(&db, b"one").unwrap();
        std::fs::write(dir.path().join("sky.db-journal"), b"j").unwrap();
        let first = move_aside(&db).unwrap();
        std::fs::write(&db, b"two").unwrap();
        let second = move_aside(&db).unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        assert!(!db.exists());
        let journal = first.with_file_name(format!(
            "{}-journal",
            first.file_name().unwrap().to_string_lossy()
        ));
        assert_eq!(std::fs::read(journal).unwrap(), b"j");
    }

    fn sqlite_err(code: i32) -> rusqlite::Error {
        rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)
    }

    #[test]
    fn only_not_a_database_and_corruption_are_unusable() {
        use rusqlite::ffi;
        for code in [ffi::SQLITE_NOTADB, ffi::SQLITE_CORRUPT] {
            assert!(matches!(classify(&sqlite_err(code)), Failure::Unusable(_)));
        }
        for code in [
            ffi::SQLITE_BUSY,
            ffi::SQLITE_LOCKED,
            ffi::SQLITE_CANTOPEN,
            ffi::SQLITE_IOERR,
            ffi::SQLITE_FULL,
            ffi::SQLITE_NOMEM,
            ffi::SQLITE_READONLY,
            ffi::SQLITE_PERM,
        ] {
            assert!(
                matches!(classify(&sqlite_err(code)), Failure::Other(_)),
                "code {code} must not move the file aside"
            );
        }
    }

    #[test]
    fn garbage_file_is_unusable_and_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sky.db");
        std::fs::write(&db, b"this is definitely not a sqlite database file at all").unwrap();
        let opened = open(&db);
        assert!(opened.read_only.is_none());
        assert_eq!(version(&opened.conn), SCHEMA_VERSION);
        let moved: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".invalid-"))
            .collect();
        assert_eq!(moved.len(), 1);
    }

    #[test]
    fn an_unopenable_path_falls_back_to_memory_and_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        // A directory where the file should be: SQLITE_CANTOPEN, not corruption.
        let db = dir.path().join("sky.db");
        std::fs::create_dir(&db).unwrap();
        std::fs::write(db.join("keep.txt"), b"x").unwrap();
        let opened = open(&db);
        assert!(opened.read_only.is_none());
        assert_eq!(version(&opened.conn), SCHEMA_VERSION);
        assert!(opened
            .warnings
            .iter()
            .any(|w| w.contains("cannot be saved this session") && w.contains("chat history")));
        assert!(opened.history_unavailable.is_some());
        assert!(db.is_dir(), "the path must not be moved aside");
        assert!(db.join("keep.txt").exists());
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["sky.db"]);
    }

    #[test]
    fn a_newer_but_healthy_file_is_read_only_and_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sky.db");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch("CREATE TABLE settings (key TEXT, value TEXT, updated_at INTEGER); PRAGMA user_version = 99;")
                .unwrap();
        }
        let before = std::fs::read(&db).unwrap();
        let opened = open(&db);
        assert!(opened.read_only.is_some());
        assert_eq!(version(&opened.conn), 99);
        assert!(opened.conn.execute("CREATE TABLE x (y)", []).is_err());
        drop(opened);
        assert_eq!(std::fs::read(&db).unwrap(), before);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_newer_file_is_reported_before_any_integrity_check() {
        // A newer file whose contents this build cannot judge must still be
        // reported as newer, not corrupt. Bump the version of a file that
        // would otherwise be checked.
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("sky.db");
        {
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE future (a INTEGER); CREATE INDEX f ON future(a); PRAGMA user_version = 7;",
            )
            .unwrap();
        }
        assert!(matches!(
            try_open(&db, MIGRATIONS),
            Ok(Attempt::Newer { version: 7, .. })
        ));
    }

    #[test]
    fn move_aside_moves_the_main_file_last_and_rolls_back_on_error() {
        let dir = tempfile::tempdir().unwrap();
        let main = dir.path().join("sky.db");
        let journal = dir.path().join("sky.db-journal");
        let wal = dir.path().join("sky.db-wal");
        std::fs::write(&main, b"m").unwrap();
        std::fs::write(&journal, b"j").unwrap();
        std::fs::write(&wal, b"w").unwrap();
        let plan = vec![
            (journal.clone(), dir.path().join("b-journal")),
            (wal.clone(), dir.path().join("b-wal")),
            (main.clone(), dir.path().join("b")),
        ];
        // Fail on the main file: the two side files must come back.
        let result = rename_all(&plan, |from, to| {
            if from == main {
                Err(std::io::Error::other("boom"))
            } else {
                std::fs::rename(from, to)
            }
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&main).unwrap(), b"m");
        assert_eq!(std::fs::read(&journal).unwrap(), b"j");
        assert_eq!(std::fs::read(&wal).unwrap(), b"w");
        assert!(!dir.path().join("b-journal").exists());
        assert!(!dir.path().join("b-wal").exists());
        // Order check on the real implementation.
        let backup = move_aside(&main).unwrap();
        assert!(backup.exists());
        assert!(!main.exists() && !journal.exists() && !wal.exists());
    }

    #[cfg(unix)]
    #[test]
    fn database_and_its_folder_are_private_to_the_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let path = data.join("sky.db");
        let opened = open(&path);
        assert!(opened.read_only.is_none());
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&path), 0o600);
        assert_eq!(mode(&data), 0o700);
    }
}
