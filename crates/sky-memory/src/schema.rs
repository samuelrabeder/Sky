//! SQLite schemas. Entry `i` upgrades from version `i` to `i + 1`; never edit
//! a shipped script, append a new one.

/// `memory.db`: the memories the user sees and controls. Backed up.
pub(crate) const MEMORY_MIGRATIONS: &[&str] = &["
    CREATE TABLE meta (
        key   TEXT PRIMARY KEY NOT NULL,
        value TEXT NOT NULL                    -- JSON
    );

    CREATE TABLE memories (
        id               INTEGER PRIMARY KEY,
        uid              TEXT NOT NULL UNIQUE,
        kind             TEXT NOT NULL,        -- shortTerm, longTerm, ...
        scope            TEXT NOT NULL DEFAULT '',  -- project / conversation / app id; '' = global
        subject          TEXT,                 -- normalised key for conflict detection
        title            TEXT NOT NULL DEFAULT '',
        content          TEXT NOT NULL,
        content_hash     TEXT NOT NULL,
        metadata         TEXT NOT NULL DEFAULT '{}',  -- JSON object
        origin           TEXT NOT NULL,        -- user, assistant, summary, import, system
        status           TEXT NOT NULL DEFAULT 'active',  -- active, superseded
        superseded_by    TEXT,
        importance       REAL NOT NULL DEFAULT 0.5,
        pinned           INTEGER NOT NULL DEFAULT 0,
        created_at       INTEGER NOT NULL,
        updated_at       INTEGER NOT NULL,
        last_accessed_at INTEGER,
        access_count     INTEGER NOT NULL DEFAULT 0,
        expires_at       INTEGER
    );
    CREATE INDEX memories_kind_scope ON memories (kind, scope, status);
    CREATE INDEX memories_hash       ON memories (content_hash);
    CREATE INDEX memories_subject    ON memories (subject) WHERE subject IS NOT NULL;
    CREATE INDEX memories_expires    ON memories (expires_at) WHERE expires_at IS NOT NULL;
    CREATE INDEX memories_updated    ON memories (updated_at);

    CREATE VIRTUAL TABLE memories_fts USING fts5(
        title, content,
        content = 'memories', content_rowid = 'id',
        tokenize = 'unicode61 remove_diacritics 2'
    );
    -- Deleted text must not linger in the index (FTS5 has its own switch).
    INSERT INTO memories_fts (memories_fts, rank) VALUES ('secure-delete', 1);
    -- Document counts per term, to pick the rarest words for candidate lookups.
    CREATE VIRTUAL TABLE memories_vocab USING fts5vocab(memories_fts, 'row');
    CREATE TRIGGER memories_ai AFTER INSERT ON memories BEGIN
        INSERT INTO memories_fts (rowid, title, content) VALUES (new.id, new.title, new.content);
    END;
    CREATE TRIGGER memories_ad AFTER DELETE ON memories BEGIN
        INSERT INTO memories_fts (memories_fts, rowid, title, content)
        VALUES ('delete', old.id, old.title, old.content);
    END;
    CREATE TRIGGER memories_au AFTER UPDATE OF title, content ON memories BEGIN
        INSERT INTO memories_fts (memories_fts, rowid, title, content)
        VALUES ('delete', old.id, old.title, old.content);
        INSERT INTO memories_fts (rowid, title, content) VALUES (new.id, new.title, new.content);
    END;

    -- Optional vectors; scale + signed bytes (see embed.rs).
    CREATE TABLE memory_vectors (
        memory_id INTEGER PRIMARY KEY REFERENCES memories (id) ON DELETE CASCADE,
        model     TEXT NOT NULL,
        dim       INTEGER NOT NULL,
        scale     REAL NOT NULL,
        vec       BLOB NOT NULL
    );
    CREATE INDEX memory_vectors_model ON memory_vectors (model);

    CREATE TABLE memory_conflicts (
        id          INTEGER PRIMARY KEY,
        first_id    INTEGER NOT NULL REFERENCES memories (id) ON DELETE CASCADE,
        second_id   INTEGER NOT NULL REFERENCES memories (id) ON DELETE CASCADE,
        reason      TEXT NOT NULL,
        detected_at INTEGER NOT NULL,
        resolved    INTEGER NOT NULL DEFAULT 0,
        UNIQUE (first_id, second_id)
    );
    CREATE INDEX memory_conflicts_second ON memory_conflicts (second_id);

    -- What happened to memories. Never holds memory text.
    CREATE TABLE memory_events (
        id         INTEGER PRIMARY KEY,
        at         INTEGER NOT NULL,
        action     TEXT NOT NULL,   -- created, edited, deleted, used, merged, expired, ...
        memory_uid TEXT,
        kind       TEXT,
        detail     TEXT
    );
    CREATE INDEX memory_events_at ON memory_events (at);
    "];

/// `documents.db`: the local document index. A rebuildable cache of files
/// the user shared; it is not backed up and may be deleted at any time.
pub(crate) const DOCUMENT_MIGRATIONS: &[&str] = &[
    "
    CREATE TABLE doc_roots (
        id              INTEGER PRIMARY KEY,
        path            TEXT NOT NULL UNIQUE,   -- canonical absolute path
        added_at        INTEGER NOT NULL,
        last_indexed_at INTEGER
    );

    CREATE TABLE doc_files (
        id           INTEGER PRIMARY KEY,
        root_id      INTEGER NOT NULL REFERENCES doc_roots (id) ON DELETE CASCADE,
        rel_path     TEXT NOT NULL,
        format       TEXT NOT NULL,
        size         INTEGER NOT NULL,
        mtime        INTEGER NOT NULL,
        content_hash TEXT NOT NULL,
        status       TEXT NOT NULL,             -- indexed, skipped, error
        note         TEXT,
        chunk_count  INTEGER NOT NULL DEFAULT 0,
        indexed_at   INTEGER NOT NULL,
        UNIQUE (root_id, rel_path)
    );

    CREATE TABLE doc_chunks (
        id      INTEGER PRIMARY KEY,
        file_id INTEGER NOT NULL REFERENCES doc_files (id) ON DELETE CASCADE,
        ord     INTEGER NOT NULL,
        loc     TEXT NOT NULL DEFAULT '',       -- page, line range, heading
        text    TEXT NOT NULL
    );
    CREATE INDEX doc_chunks_file ON doc_chunks (file_id, ord);

    CREATE VIRTUAL TABLE doc_chunks_fts USING fts5(
        text,
        content = 'doc_chunks', content_rowid = 'id',
        tokenize = 'unicode61 remove_diacritics 2'
    );
    INSERT INTO doc_chunks_fts (doc_chunks_fts, rank) VALUES ('secure-delete', 1);
    CREATE TRIGGER doc_chunks_ai AFTER INSERT ON doc_chunks BEGIN
        INSERT INTO doc_chunks_fts (rowid, text) VALUES (new.id, new.text);
    END;
    CREATE TRIGGER doc_chunks_ad AFTER DELETE ON doc_chunks BEGIN
        INSERT INTO doc_chunks_fts (doc_chunks_fts, rowid, text) VALUES ('delete', old.id, old.text);
    END;

    CREATE TABLE doc_vectors (
        chunk_id INTEGER PRIMARY KEY REFERENCES doc_chunks (id) ON DELETE CASCADE,
        model    TEXT NOT NULL,
        dim      INTEGER NOT NULL,
        scale    REAL NOT NULL,
        vec      BLOB NOT NULL
    );
    CREATE INDEX doc_vectors_model ON doc_vectors (model);
    ",
];
