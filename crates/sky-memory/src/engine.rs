//! The memory engine: storage tiers, configuration, CRUD and audit events.
//!
//! Storage:
//! - `memory.db` holds every memory except [`MemoryKind::Temporary`] ones;
//! - an in-memory database holds temporary memories (never written to disk);
//! - `documents.db` holds the document index (see [`crate::docs`]).
//!
//! All three use the recovering opener of `sky-store`. Memories are addressed
//! by their `uid`, which is unique across the persistent and the temporary
//! tier.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

use rusqlite::{params, Connection, OptionalExtension};
use serde_json::Value;

use crate::conflicts;
use crate::embed::{quantize, Embedder};
use crate::error::{MemoryError, Result};
use crate::model::*;
use crate::schema::{DOCUMENT_MIGRATIONS, MEMORY_MIGRATIONS};
use crate::sensitive::{self, SensitiveKind};
use crate::text;

const CONFIG_KEY: &str = "config";
const LAST_BACKUP_KEY: &str = "lastBackupAt";
const EVENT_LIMIT: i64 = 5_000;

type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The engine plus the problems met while opening it.
pub struct Opened {
    pub engine: MemoryEngine,
    /// Human-readable notices worth showing to the user (recovered or
    /// read-only databases, restored backups).
    pub warnings: Vec<String>,
}

pub struct MemoryEngine {
    pub(crate) mem: Mutex<Connection>,
    pub(crate) tmp: Mutex<Connection>,
    pub(crate) docs: Mutex<Connection>,
    pub(crate) dir: Option<PathBuf>,
    read_only: Option<String>,
    volatile_storage: bool,
    embedder: RwLock<Option<Arc<dyn Embedder>>>,
    pub(crate) extractor: RwLock<crate::docs::Extractor>,
    pub(crate) backup_lock: Mutex<()>,
    clock: RwLock<Clock>,
    config: RwLock<MemoryConfig>,
}

fn lock(m: &Mutex<Connection>) -> MutexGuard<'_, Connection> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Folds the write-ahead log into the database file and empties it, so text
/// that was just deleted does not survive in old log frames. Best effort: it
/// is skipped when another connection is reading, and does nothing for
/// in-memory databases.
pub(crate) fn scrub_wal(conn: &Connection) {
    let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
}

pub(crate) fn configure(conn: &Connection, wal: bool) -> rusqlite::Result<()> {
    conn.pragma_update(None, "foreign_keys", true)?;
    // Deleted content is overwritten with zeros instead of lingering in free pages.
    conn.pragma_update(None, "secure_delete", true)?;
    conn.busy_timeout(std::time::Duration::from_secs(5))?;
    if wal {
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
    }
    Ok(())
}

impl MemoryEngine {
    /// Opens (creating and migrating if needed) the memory databases in `dir`.
    /// Never fails; see `sky-store` for the fallbacks. An unusable `memory.db`
    /// is moved aside and the newest verified backup is restored.
    pub fn open(dir: &Path) -> Opened {
        Self::open_with_clock(dir, Arc::new(sky_store::now_secs))
    }

    /// [`open`](Self::open) with a custom time source (unix seconds), used
    /// for retention and backups from the first moment. Meant for tests.
    pub fn open_with_clock(dir: &Path, clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Opened {
        let mut warnings = Vec::new();
        let mem = sky_store::open_database(&dir.join("memory.db"), MEMORY_MIGRATIONS, "memory");
        warnings.extend(mem.warnings.clone());
        let read_only = mem.read_only.clone();
        let mem_conn = mem.conn;
        if read_only.is_none() {
            if let Err(e) = configure(&mem_conn, !mem.volatile) {
                warnings.push(format!(
                    "Memory database settings could not be applied: {e}"
                ));
            }
        }
        let docs = sky_store::open_database(
            &dir.join("documents.db"),
            DOCUMENT_MIGRATIONS,
            "document index",
        );
        warnings.extend(docs.warnings.clone());
        if docs.read_only.is_none() {
            if let Err(e) = configure(&docs.conn, !docs.volatile) {
                warnings.push(format!("Document index settings could not be applied: {e}"));
            }
        }
        let engine = Self::assemble(
            mem_conn,
            docs.conn,
            Some(dir.to_path_buf()),
            read_only,
            mem.volatile,
        );
        *engine.clock.write().unwrap_or_else(|e| e.into_inner()) = clock;
        if mem.moved_aside.is_some() && !mem.volatile {
            match engine.restore_latest_backup() {
                Ok(Some(info)) => warnings.push(format!(
                    "Memory was restored from the backup {}. Changes made after it are lost.",
                    info.file_name
                )),
                Ok(None) => warnings.push(
                    "No usable memory backup was found; memory starts empty. The damaged file was kept next to the new one."
                        .into(),
                ),
                Err(e) => warnings.push(format!("Restoring a memory backup failed: {e}")),
            }
        }
        engine.reload_config(&mut warnings);
        if let Err(e) = engine.purge_expired() {
            warnings.push(format!("Expired memories could not be removed: {e}"));
        }
        if let Err(e) = engine.backup_if_due() {
            warnings.push(format!("Automatic memory backup failed: {e}"));
        }
        Opened { engine, warnings }
    }

    /// A private in-memory engine. Nothing is persisted; backups are unavailable.
    pub fn open_in_memory() -> Opened {
        let mem = sky_store::open_memory_database(MEMORY_MIGRATIONS)
            .expect("an in-memory SQLite database can always be created");
        let docs = sky_store::open_memory_database(DOCUMENT_MIGRATIONS)
            .expect("an in-memory SQLite database can always be created");
        let _ = configure(&mem, false);
        let _ = configure(&docs, false);
        let engine = Self::assemble(mem, docs, None, None, true);
        Opened {
            engine,
            warnings: Vec::new(),
        }
    }

    fn assemble(
        mem: Connection,
        docs: Connection,
        dir: Option<PathBuf>,
        read_only: Option<String>,
        volatile_storage: bool,
    ) -> Self {
        let tmp = sky_store::open_memory_database(MEMORY_MIGRATIONS)
            .expect("an in-memory SQLite database can always be created");
        let _ = configure(&tmp, false);
        Self {
            mem: Mutex::new(mem),
            tmp: Mutex::new(tmp),
            docs: Mutex::new(docs),
            dir,
            read_only,
            volatile_storage,
            embedder: RwLock::new(None),
            extractor: RwLock::new(crate::docs::Extractor::None),
            backup_lock: Mutex::new(()),
            clock: RwLock::new(Arc::new(sky_store::now_secs)),
            config: RwLock::new(MemoryConfig::default()),
        }
    }

    pub(crate) fn reload_config(&self, warnings: &mut Vec<String>) {
        let loaded: Result<Option<String>> = (|| {
            Ok(lock(&self.mem)
                .query_row("SELECT value FROM meta WHERE key = ?1", [CONFIG_KEY], |r| {
                    r.get(0)
                })
                .optional()?)
        })();
        match loaded {
            Ok(Some(json)) => match serde_json::from_str::<MemoryConfig>(&json) {
                Ok(c) => *self.config.write().unwrap_or_else(|e| e.into_inner()) = c,
                Err(e) => warnings.push(format!(
                    "Stored memory settings were not readable ({e}); defaults are used and memory stays off."
                )),
            },
            Ok(None) => {}
            Err(e) => warnings.push(format!("Memory settings could not be read: {e}")),
        }
    }

    // ----- plumbing ---------------------------------------------------------

    /// Why writes are blocked, if they are.
    pub fn read_only_reason(&self) -> Option<&str> {
        self.read_only.as_deref()
    }

    /// True when memories cannot be saved to disk this session.
    pub fn is_volatile(&self) -> bool {
        self.volatile_storage
    }

    pub(crate) fn writable(&self) -> Result<()> {
        match &self.read_only {
            Some(r) => Err(MemoryError::ReadOnly(r.clone())),
            None => Ok(()),
        }
    }

    pub(crate) fn now(&self) -> i64 {
        (self.clock.read().unwrap_or_else(|e| e.into_inner()))()
    }

    /// Replaces the time source (tests).
    pub fn set_clock(&self, clock: impl Fn() -> i64 + Send + Sync + 'static) {
        *self.clock.write().unwrap_or_else(|e| e.into_inner()) = Arc::new(clock);
    }

    /// Sets the embedder used when `vectorSearch` is on. `None` removes it.
    pub fn set_embedder(&self, embedder: Option<Arc<dyn Embedder>>) {
        *self.embedder.write().unwrap_or_else(|e| e.into_inner()) = embedder;
    }

    pub fn embedder(&self) -> Option<Arc<dyn Embedder>> {
        self.embedder
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub(crate) fn tier(&self, kind: MemoryKind) -> MutexGuard<'_, Connection> {
        if kind.is_volatile() {
            lock(&self.tmp)
        } else {
            lock(&self.mem)
        }
    }

    pub(crate) fn lock_docs(&self) -> MutexGuard<'_, Connection> {
        lock(&self.docs)
    }

    pub(crate) fn lock_mem(&self) -> MutexGuard<'_, Connection> {
        lock(&self.mem)
    }

    pub(crate) fn lock_tmp(&self) -> MutexGuard<'_, Connection> {
        lock(&self.tmp)
    }

    /// The vector embedder to use, if vectors are on and an embedder is set.
    pub(crate) fn active_embedder(&self) -> Option<Arc<dyn Embedder>> {
        if self.config().vector_search {
            self.embedder()
        } else {
            None
        }
    }

    pub(crate) fn embed_one(&self, e: &dyn Embedder, input: &str) -> Result<Vec<f32>> {
        let mut out = e
            .embed(&[input.to_string()])
            .map_err(MemoryError::Embedding)?;
        let v = out
            .pop()
            .ok_or_else(|| MemoryError::Embedding("no vector returned".into()))?;
        check_vector(e, &v)?;
        Ok(v)
    }

    // ----- resources --------------------------------------------------------

    /// What the engine holds in memory right now.
    pub fn footprint(&self) -> Footprint {
        let embedder = self.embedder();
        Footprint {
            embedder_model: embedder.as_ref().map(|e| e.model_id().to_string()),
            embedder_bytes: embedder.as_ref().map_or(0, |e| e.resident_bytes()),
            // SAFETY: `sqlite3_memory_used` takes no arguments and is thread-safe.
            // It counts SQLite's allocations across all connections of the process.
            sqlite_bytes: u64::try_from(unsafe { rusqlite::ffi::sqlite3_memory_used() })
                .unwrap_or(0),
        }
    }

    /// Gives memory back: shrinks the SQLite page caches and unloads the
    /// embedder. Call when Sky has been idle.
    pub fn trim_memory(&self) {
        for conn in [&self.mem, &self.tmp, &self.docs] {
            let conn = lock(conn);
            let _ = conn.execute_batch("PRAGMA shrink_memory");
        }
        if let Some(e) = self.embedder() {
            e.unload();
        }
    }

    // ----- configuration ----------------------------------------------------

    pub fn config(&self) -> MemoryConfig {
        self.config
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn update_config(&self, patch: ConfigPatch) -> Result<MemoryConfig> {
        self.writable()?;
        let mut cfg = self.config();
        if let Some(v) = patch.enabled {
            cfg.enabled = v;
        }
        if let Some(v) = patch.allow_remote {
            cfg.allow_remote = v;
        }
        if let Some(v) = patch.auto_capture {
            cfg.auto_capture = v;
        }
        if let Some(v) = patch.vector_search {
            cfg.vector_search = v;
        }
        if let Some(v) = patch.documents_enabled {
            cfg.documents_enabled = v;
        }
        if let Some(map) = patch.retention_days {
            for (kind, days) in map {
                if days.is_some_and(|d| d == 0 || d > 36_500) {
                    return Err(MemoryError::Invalid(
                        "retention must be between 1 and 36500 days".into(),
                    ));
                }
                cfg.retention_days.insert(kind, days);
            }
        }
        if let Some(map) = patch.half_life_days {
            for (kind, days) in map {
                if !days.is_finite() || !(0.0..=36_500.0).contains(&days) {
                    return Err(MemoryError::Invalid(
                        "half-life must be between 0 and 36500 days".into(),
                    ));
                }
                cfg.half_life_days.insert(kind, days);
            }
        }
        if let Some(v) = patch.max_short_term {
            if !(1..=100_000).contains(&v) {
                return Err(MemoryError::Invalid(
                    "maxShortTerm must be between 1 and 100000".into(),
                ));
            }
            cfg.max_short_term = v;
        }
        if let Some(v) = patch.backup_keep {
            if !(1..=100).contains(&v) {
                return Err(MemoryError::Invalid(
                    "backupKeep must be between 1 and 100".into(),
                ));
            }
            cfg.backup_keep = v;
        }
        if let Some(v) = patch.auto_backup_hours {
            if v > 24 * 365 {
                return Err(MemoryError::Invalid(
                    "autoBackupHours must be at most 8760".into(),
                ));
            }
            cfg.auto_backup_hours = v;
        }
        let json = serde_json::to_string(&cfg).map_err(|e| MemoryError::Database(e.to_string()))?;
        lock(&self.mem).execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![CONFIG_KEY, json],
        )?;
        *self.config.write().unwrap_or_else(|e| e.into_inner()) = cfg.clone();
        Ok(cfg)
    }

    pub(crate) fn require_enabled(&self) -> Result<MemoryConfig> {
        let cfg = self.config();
        if cfg.enabled {
            Ok(cfg)
        } else {
            Err(MemoryError::Disabled)
        }
    }

    pub(crate) fn meta_get(&self, key: &str) -> Result<Option<String>> {
        Ok(lock(&self.mem)
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub(crate) fn meta_set(&self, key: &str, value: &str) -> Result<()> {
        lock(&self.mem).execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }

    pub(crate) fn last_backup_at(&self) -> Result<Option<i64>> {
        Ok(self
            .meta_get(LAST_BACKUP_KEY)?
            .and_then(|v| v.parse::<i64>().ok()))
    }

    pub(crate) fn set_last_backup_at(&self, at: i64) -> Result<()> {
        self.meta_set(LAST_BACKUP_KEY, &at.to_string())
    }

    // ----- add --------------------------------------------------------------

    /// Stores a memory.
    ///
    /// Fails with [`MemoryError::Disabled`] when memory is off and with
    /// [`MemoryError::AutoCaptureOff`] for assistant or summary origins when
    /// automatic capture is off. Credentials and similar values are never
    /// stored automatically; see [`crate::sensitive`] for what is detected.
    pub fn add(&self, new: NewMemory) -> Result<AddOutcome> {
        let cfg = self.require_enabled()?;
        self.writable()?;
        if new.origin.is_automatic() && !cfg.auto_capture {
            return Err(MemoryError::AutoCaptureOff);
        }
        let prepared = self.prepare(new, &cfg)?;
        let now = self.now();
        let embedding = self.embed_for(&prepared.content, &prepared.title);
        let outcome = {
            let mut conn = self.tier(prepared.kind);
            let tx = conn.transaction()?;
            let out = insert(&tx, &prepared, embedding.as_ref(), now, &cfg)?;
            tx.commit()?;
            out
        };
        Ok(outcome)
    }

    /// Stores many memories in one transaction per tier. Each input is
    /// checked exactly as in [`add`](Self::add); the result has one entry per
    /// input in order. Embeddings are computed before the transaction.
    pub fn add_many(&self, items: Vec<NewMemory>) -> Result<Vec<Result<AddOutcome>>> {
        let cfg = self.require_enabled()?;
        self.writable()?;
        let now = self.now();
        let mut prepared: Vec<Result<Prepared>> = Vec::with_capacity(items.len());
        for new in items {
            if new.origin.is_automatic() && !cfg.auto_capture {
                prepared.push(Err(MemoryError::AutoCaptureOff));
            } else {
                prepared.push(self.prepare(new, &cfg));
            }
        }
        let embeddings = self.embed_batch(&prepared);
        let mut results: Vec<Option<Result<AddOutcome>>> =
            (0..prepared.len()).map(|_| None).collect();
        for volatile in [false, true] {
            let mut conn = if volatile {
                lock(&self.tmp)
            } else {
                lock(&self.mem)
            };
            let mut tx = conn.transaction()?;
            for (i, p) in prepared.iter().enumerate() {
                if let Ok(p) = p {
                    if p.kind.is_volatile() == volatile {
                        let sp = tx.savepoint_with_name("item")?;
                        let r = insert(&sp, p, embeddings[i].as_ref(), now, &cfg);
                        if r.is_ok() {
                            sp.commit()?;
                        }
                        results[i] = Some(r);
                    }
                }
            }
            tx.commit()?;
        }
        Ok(prepared
            .into_iter()
            .zip(results)
            .map(|(p, r)| match (p, r) {
                (Err(e), _) => Err(e),
                (Ok(_), Some(r)) => r,
                (Ok(_), None) => Err(MemoryError::Database("item was not processed".into())),
            })
            .collect())
    }

    fn embed_batch(&self, prepared: &[Result<Prepared>]) -> Vec<Option<(String, Vec<f32>)>> {
        let mut out: Vec<Option<(String, Vec<f32>)>> = vec![None; prepared.len()];
        let Some(e) = self.active_embedder() else {
            return out;
        };
        let idx: Vec<usize> = prepared
            .iter()
            .enumerate()
            .filter_map(|(i, p)| p.as_ref().ok().map(|_| i))
            .collect();
        for chunk in idx.chunks(64) {
            let texts: Vec<String> = chunk
                .iter()
                .filter_map(|i| prepared[*i].as_ref().ok())
                .map(|p| embed_text(&p.title, &p.content))
                .collect();
            if let Ok(vectors) = e.embed(&texts) {
                if vectors.len() == chunk.len() {
                    for (i, v) in chunk.iter().zip(vectors) {
                        if check_vector(e.as_ref(), &v).is_ok() {
                            out[*i] = Some((e.model_id().to_string(), v));
                        }
                    }
                }
            }
        }
        out
    }

    pub(crate) fn embed_for(&self, content: &str, title: &str) -> Option<(String, Vec<f32>)> {
        let e = self.active_embedder()?;
        self.embed_one(e.as_ref(), &embed_text(title, content))
            .ok()
            .map(|v| (e.model_id().to_string(), v))
    }

    /// Validation and the sensitive-data policy, shared by add and import.
    pub(crate) fn prepare(&self, new: NewMemory, cfg: &MemoryConfig) -> Result<Prepared> {
        validate_text("content", &new.content, MAX_CONTENT_CHARS)?;
        validate_text("title", &new.title, MAX_TITLE_CHARS)?;
        validate_text("scope", &new.scope, MAX_SCOPE_CHARS)?;
        if let Some(s) = &new.subject {
            validate_text("subject", s, MAX_SUBJECT_CHARS)?;
        }
        validate_metadata(&new.metadata)?;
        if new.content.trim().is_empty() {
            return Err(MemoryError::Invalid("content is empty".into()));
        }
        if let Some(i) = new.importance {
            if !i.is_finite() || !(0.0..=1.0).contains(&i) {
                return Err(MemoryError::Invalid(
                    "importance must be between 0 and 1".into(),
                ));
            }
        }
        if new.ttl_secs.is_some_and(|t| t <= 0) {
            return Err(MemoryError::Invalid("ttlSecs must be positive".into()));
        }
        let _ = cfg;
        let (content, title, redacted) =
            apply_sensitive_policy(new.origin, new.confirm_sensitive, &new.content, &new.title)?;
        let now = self.now();
        Ok(Prepared {
            kind: new.kind,
            scope: new.scope.trim().to_string(),
            subject: new.subject.as_deref().and_then(normalize_subject),
            title: title.trim().to_string(),
            content: content.trim().to_string(),
            metadata: new.metadata,
            origin: new.origin,
            importance: new.importance.unwrap_or(0.5),
            pinned: new.pinned,
            expires_at: new.ttl_secs.map(|t| now.saturating_add(t)),
            on_duplicate: new.on_duplicate,
            redacted,
        })
    }

    // ----- read -------------------------------------------------------------

    /// One memory by uid, from either tier.
    pub fn get(&self, uid: &str) -> Result<Memory> {
        for conn in [&self.mem, &self.tmp] {
            if let Some((_, m)) = load_by_uid(&lock(conn), uid)? {
                return Ok(m);
            }
        }
        Err(MemoryError::NotFound(uid.to_string()))
    }

    /// Lists memories, newest edit first. Works while memory is off so the
    /// user can always see and clean up what is stored.
    pub fn list(&self, filter: &ListFilter) -> Result<Vec<Memory>> {
        let limit = match filter.limit {
            0 => 100,
            n => n.min(500),
        };
        let mut sql = format!("SELECT {MEMORY_COLUMNS} FROM memories m WHERE 1=1");
        let mut args: Vec<rusqlite::types::Value> = Vec::new();
        if !filter.include_superseded {
            sql.push_str(" AND m.status = 'active'");
        }
        if let Some(kinds) = &filter.kinds {
            if kinds.is_empty() {
                return Ok(Vec::new());
            }
            let marks = vec!["?"; kinds.len()].join(",");
            sql.push_str(&format!(" AND m.kind IN ({marks})"));
            args.extend(kinds.iter().map(|k| k.as_str().to_string().into()));
        }
        if let Some(scope) = &filter.scope {
            sql.push_str(" AND m.scope = ?");
            args.push(scope.clone().into());
        }
        if let Some(origin) = filter.origin {
            sql.push_str(" AND m.origin = ?");
            args.push(origin.as_str().to_string().into());
        }
        if filter.pinned_only {
            sql.push_str(" AND m.pinned = 1");
        }
        let wants = |volatile: bool| {
            filter
                .kinds
                .as_ref()
                .is_none_or(|ks| ks.iter().any(|k| k.is_volatile() == volatile))
        };
        let mut all = Vec::new();
        // Each tier returns offset+limit rows so paging across tiers is exact.
        let want = filter.offset + limit;
        let page_sql = format!("{sql} ORDER BY m.updated_at DESC, m.id DESC LIMIT {want}");
        for (volatile, conn) in [(false, &self.mem), (true, &self.tmp)] {
            if !wants(volatile) {
                continue;
            }
            let conn = lock(conn);
            let mut stmt = conn.prepare(&page_sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(args.iter()), row_to_memory)?;
            for r in rows {
                all.push(r?);
            }
        }
        // Stable: ties keep each tier's own (updated_at, id) order, persistent
        // tier first, so paging with an offset never repeats or skips a row.
        all.sort_by_key(|m| std::cmp::Reverse(m.updated_at));
        Ok(all.into_iter().skip(filter.offset).take(limit).collect())
    }

    pub fn stats(&self) -> Result<Stats> {
        let mut stats = Stats::default();
        for conn in [&self.mem, &self.tmp] {
            let conn = lock(conn);
            let mut stmt = conn.prepare("SELECT kind, COUNT(*) FROM memories GROUP BY kind")?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            for r in rows {
                let (kind, n) = r?;
                if let Some(kind) = MemoryKind::parse(&kind) {
                    *stats.by_kind.entry(kind).or_default() += n as u64;
                    stats.total += n as u64;
                }
            }
            stats.with_embedding +=
                conn.query_row("SELECT COUNT(*) FROM memory_vectors", [], |r| {
                    r.get::<_, i64>(0)
                })? as u64;
            stats.open_conflicts += conn.query_row(
                "SELECT COUNT(*) FROM memory_conflicts WHERE resolved = 0",
                [],
                |r| r.get::<_, i64>(0),
            )? as u64;
        }
        if let Some(dir) = &self.dir {
            stats.database_bytes = std::fs::metadata(dir.join("memory.db"))
                .map(|m| m.len())
                .unwrap_or(0);
        }
        Ok(stats)
    }

    // ----- update / delete --------------------------------------------------

    /// Edits one memory. Changed text goes through the same checks as a new
    /// memory (credentials need `confirmSensitive`), and its vector and
    /// conflicts are recomputed.
    pub fn update(&self, uid: &str, patch: MemoryPatch) -> Result<Memory> {
        let cfg = self.require_enabled()?;
        self.writable()?;
        let existing = self.get(uid)?;
        let mut m = existing.clone();
        if let Some(t) = &patch.title {
            validate_text("title", t, MAX_TITLE_CHARS)?;
            m.title = t.trim().to_string();
        }
        if let Some(c) = &patch.content {
            validate_text("content", c, MAX_CONTENT_CHARS)?;
            if c.trim().is_empty() {
                return Err(MemoryError::Invalid("content is empty".into()));
            }
            m.content = c.trim().to_string();
        }
        if patch.title.is_some() || patch.content.is_some() {
            let (content, title, _) = apply_sensitive_policy(
                Origin::User,
                patch.confirm_sensitive,
                &m.content,
                &m.title,
            )?;
            m.content = content;
            m.title = title;
        }
        if let Some(s) = &patch.subject {
            m.subject = match s {
                Some(s) => {
                    validate_text("subject", s, MAX_SUBJECT_CHARS)?;
                    normalize_subject(s)
                }
                None => None,
            };
        }
        if let Some(md) = &patch.metadata {
            validate_metadata(md)?;
            m.metadata = md.clone();
        }
        if let Some(i) = patch.importance {
            if !i.is_finite() || !(0.0..=1.0).contains(&i) {
                return Err(MemoryError::Invalid(
                    "importance must be between 0 and 1".into(),
                ));
            }
            m.importance = i;
        }
        if let Some(p) = patch.pinned {
            m.pinned = p;
        }
        if let Some(e) = patch.expires_at {
            m.expires_at = e;
        }
        let now = self.now();
        let text_changed = m.content != existing.content || m.title != existing.title;
        let embedding = if text_changed {
            self.embed_for(&m.content, &m.title)
        } else {
            None
        };
        let mut conn = self.tier(m.kind);
        let tx = conn.transaction()?;
        let (id, _) = load_by_uid(&tx, uid)?.ok_or_else(|| MemoryError::NotFound(uid.into()))?;
        let hash = text::content_hash(&m.content);
        let metadata = serde_json::to_string(&m.metadata).unwrap_or_else(|_| "{}".into());
        tx.execute(
            "UPDATE memories SET title=?2, content=?3, content_hash=?4, subject=?5, metadata=?6,
                 importance=?7, pinned=?8, expires_at=?9, updated_at=?10 WHERE id=?1",
            params![
                id,
                m.title,
                m.content,
                hash,
                m.subject,
                metadata,
                f64::from(m.importance),
                m.pinned,
                m.expires_at,
                now
            ],
        )?;
        if text_changed {
            tx.execute("DELETE FROM memory_vectors WHERE memory_id = ?1", [id])?;
            if let Some((model, v)) = &embedding {
                store_vector(&tx, id, model, v)?;
            }
        }
        if text_changed || patch.subject.is_some() {
            tx.execute(
                "DELETE FROM memory_conflicts WHERE first_id = ?1 OR second_id = ?1",
                [id],
            )?;
            conflicts::detect(&tx, id, now)?;
        }
        record_event(&tx, now, "edited", Some(uid), Some(m.kind), None)?;
        let _ = cfg;
        let out = load_by_uid(&tx, uid)?
            .map(|(_, m)| m)
            .ok_or_else(|| MemoryError::NotFound(uid.into()))?;
        tx.commit()?;
        Ok(out)
    }

    /// Permanently deletes one memory, its vector and its conflicts. Allowed
    /// while memory is off. Older backups still contain it until they are
    /// rotated out or deleted.
    pub fn delete(&self, uid: &str) -> Result<()> {
        self.writable()?;
        let now = self.now();
        for volatile in [false, true] {
            let mut conn = if volatile {
                lock(&self.tmp)
            } else {
                lock(&self.mem)
            };
            let tx = conn.transaction()?;
            if let Some((id, m)) = load_by_uid(&tx, uid)? {
                tx.execute("DELETE FROM memories WHERE id = ?1", [id])?;
                record_event(&tx, now, "deleted", Some(uid), Some(m.kind), None)?;
                tx.commit()?;
                scrub_wal(&conn);
                return Ok(());
            }
        }
        Err(MemoryError::NotFound(uid.to_string()))
    }

    /// Deletes every memory that matches `filter` (paging fields are
    /// ignored) and returns how many were removed.
    pub fn delete_matching(&self, filter: &ListFilter) -> Result<usize> {
        self.writable()?;
        let now = self.now();
        let mut f = filter.clone();
        f.offset = 0;
        f.limit = 500;
        f.include_superseded = true;
        let mut total = 0;
        loop {
            let batch = self.list(&f)?;
            if batch.is_empty() {
                break;
            }
            for m in &batch {
                let mut conn = self.tier(m.kind);
                let tx = conn.transaction()?;
                if let Some((id, _)) = load_by_uid(&tx, &m.uid)? {
                    tx.execute("DELETE FROM memories WHERE id = ?1", [id])?;
                    record_event(&tx, now, "deleted", Some(&m.uid), Some(m.kind), None)?;
                    total += 1;
                }
                tx.commit()?;
            }
        }
        if total > 0 {
            scrub_wal(&self.lock_mem());
        }
        Ok(total)
    }

    /// Recent audit events (newest first). They never contain memory text.
    pub fn events(&self, limit: usize) -> Result<Vec<MemoryEvent>> {
        let limit = limit.clamp(1, 1000) as i64;
        let mut out = Vec::new();
        for conn in [&self.mem, &self.tmp] {
            let conn = lock(conn);
            let mut stmt = conn.prepare(
                "SELECT at, action, memory_uid, kind, detail FROM memory_events
                 ORDER BY id DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map([limit], |r| {
                Ok(MemoryEvent {
                    at: r.get(0)?,
                    action: r.get(1)?,
                    memory_uid: r.get(2)?,
                    kind: r
                        .get::<_, Option<String>>(3)?
                        .and_then(|k| MemoryKind::parse(&k)),
                    detail: r.get(4)?,
                })
            })?;
            for r in rows {
                out.push(r?);
            }
        }
        out.sort_by_key(|b| std::cmp::Reverse(b.at));
        out.truncate(limit as usize);
        Ok(out)
    }
}

/// Memory held by the engine, for resource reporting.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Footprint {
    pub embedder_model: Option<String>,
    pub embedder_bytes: u64,
    pub sqlite_bytes: u64,
}

/// One audit-trail entry.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryEvent {
    pub at: i64,
    pub action: String,
    pub memory_uid: Option<String>,
    pub kind: Option<MemoryKind>,
    pub detail: Option<String>,
}

/// A validated, policy-checked [`NewMemory`].
pub(crate) struct Prepared {
    pub kind: MemoryKind,
    pub scope: String,
    pub subject: Option<String>,
    pub title: String,
    pub content: String,
    pub metadata: Value,
    pub origin: Origin,
    pub importance: f32,
    pub pinned: bool,
    pub expires_at: Option<i64>,
    pub on_duplicate: DuplicatePolicy,
    pub redacted: Vec<SensitiveKind>,
}

pub(crate) fn embed_text(title: &str, content: &str) -> String {
    if title.is_empty() {
        content.to_string()
    } else {
        format!("{title}\n{content}")
    }
}

pub(crate) fn check_vector(e: &dyn Embedder, v: &[f32]) -> Result<()> {
    if v.len() != e.dim() {
        return Err(MemoryError::Embedding(format!(
            "expected {} dimensions, got {}",
            e.dim(),
            v.len()
        )));
    }
    if v.iter().any(|x| !x.is_finite()) {
        return Err(MemoryError::Embedding(
            "vector contains NaN or infinity".into(),
        ));
    }
    Ok(())
}

/// Applies the rule: user text is refused unless confirmed, summaries are
/// redacted, everything else automatic or imported is refused.
fn apply_sensitive_policy(
    origin: Origin,
    confirmed: bool,
    content: &str,
    title: &str,
) -> Result<(String, String, Vec<SensitiveKind>)> {
    let in_content = sensitive::scan(content);
    let in_title = sensitive::scan(title);
    if in_content.is_empty() && in_title.is_empty() {
        return Ok((content.to_string(), title.to_string(), Vec::new()));
    }
    let mut kinds = sensitive::kinds(&in_content);
    kinds.extend(sensitive::kinds(&in_title));
    kinds.sort();
    kinds.dedup();
    match origin {
        Origin::User if confirmed => Ok((content.to_string(), title.to_string(), Vec::new())),
        Origin::Summary => Ok((
            sensitive::redact(content, &in_content),
            sensitive::redact(title, &in_title),
            kinds,
        )),
        _ => Err(MemoryError::Sensitive(kinds)),
    }
}

pub(crate) const MEMORY_COLUMNS: &str = "m.uid, m.kind, m.scope, m.subject, m.title, m.content, \
    m.metadata, m.origin, m.status, m.superseded_by, m.importance, m.pinned, m.created_at, \
    m.updated_at, m.last_accessed_at, m.access_count, m.expires_at, \
    EXISTS (SELECT 1 FROM memory_vectors v WHERE v.memory_id = m.id)";

pub(crate) fn row_to_memory(r: &rusqlite::Row<'_>) -> rusqlite::Result<Memory> {
    row_to_memory_at(r, 0)
}

pub(crate) fn load_by_uid(conn: &Connection, uid: &str) -> Result<Option<(i64, Memory)>> {
    let sql = format!("SELECT m.id, {MEMORY_COLUMNS} FROM memories m WHERE m.uid = ?1");
    Ok(conn
        .query_row(&sql, [uid], |r| {
            let id: i64 = r.get(0)?;
            let m = row_to_memory_at(r, 1)?;
            Ok((id, m))
        })
        .optional()?)
}

pub(crate) fn row_to_memory_at(r: &rusqlite::Row<'_>, o: usize) -> rusqlite::Result<Memory> {
    let kind: String = r.get(o + 1)?;
    let origin: String = r.get(o + 7)?;
    let status: String = r.get(o + 8)?;
    let metadata: String = r.get(o + 6)?;
    Ok(Memory {
        uid: r.get(o)?,
        kind: MemoryKind::parse(&kind).unwrap_or(MemoryKind::LongTerm),
        scope: r.get(o + 2)?,
        subject: r.get(o + 3)?,
        title: r.get(o + 4)?,
        content: r.get(o + 5)?,
        metadata: serde_json::from_str(&metadata)
            .unwrap_or_else(|_| Value::Object(Default::default())),
        origin: Origin::parse(&origin).unwrap_or(Origin::User),
        status: Status::parse(&status),
        superseded_by: r.get(o + 9)?,
        importance: r.get::<_, f64>(o + 10)? as f32,
        pinned: r.get(o + 11)?,
        created_at: r.get(o + 12)?,
        updated_at: r.get(o + 13)?,
        last_accessed_at: r.get(o + 14)?,
        access_count: r.get::<_, i64>(o + 15)?.max(0) as u32,
        expires_at: r.get(o + 16)?,
        has_embedding: r.get(o + 17)?,
    })
}

pub(crate) fn store_vector(conn: &Connection, id: i64, model: &str, v: &[f32]) -> Result<()> {
    let q = quantize(v);
    conn.execute(
        "INSERT OR REPLACE INTO memory_vectors (memory_id, model, dim, scale, vec)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, model, v.len() as i64, f64::from(q.scale), q.bytes],
    )?;
    Ok(())
}

pub(crate) fn record_event(
    conn: &Connection,
    at: i64,
    action: &str,
    uid: Option<&str>,
    kind: Option<MemoryKind>,
    detail: Option<&str>,
) -> Result<()> {
    conn.execute(
        "INSERT INTO memory_events (at, action, memory_uid, kind, detail) VALUES (?1,?2,?3,?4,?5)",
        params![at, action, uid, kind.map(MemoryKind::as_str), detail],
    )?;
    // Keep the trail bounded.
    conn.execute(
        "DELETE FROM memory_events WHERE id <= (SELECT MAX(id) FROM memory_events) - ?1",
        [EVENT_LIMIT],
    )?;
    Ok(())
}

/// Inserts a prepared memory inside an open transaction: duplicate check,
/// row, vector, conflicts, short-term cap and audit event.
pub(crate) fn insert(
    tx: &Connection,
    p: &Prepared,
    embedding: Option<&(String, Vec<f32>)>,
    now: i64,
    cfg: &MemoryConfig,
) -> Result<AddOutcome> {
    let hash = text::content_hash(&p.content);
    if p.on_duplicate != DuplicatePolicy::KeepBoth {
        if let Some((uid, similarity)) =
            conflicts::find_duplicate(tx, p.kind, &p.scope, &hash, &p.content, embedding)?
        {
            let merged = p.on_duplicate == DuplicatePolicy::Merge;
            if merged {
                tx.execute(
                    "UPDATE memories SET updated_at = ?2, importance = MAX(importance, ?3),
                         pinned = pinned OR ?4 WHERE uid = ?1",
                    params![uid, now, f64::from(p.importance), p.pinned],
                )?;
                record_event(tx, now, "merged", Some(&uid), Some(p.kind), None)?;
            }
            let (_, existing) =
                load_by_uid(tx, &uid)?.ok_or_else(|| MemoryError::NotFound(uid.clone()))?;
            return Ok(AddOutcome::Duplicate {
                existing: Box::new(existing),
                similarity,
                merged,
            });
        }
    }
    let uid = uuid::Uuid::new_v4().simple().to_string();
    let metadata = serde_json::to_string(&p.metadata).unwrap_or_else(|_| "{}".into());
    tx.execute(
        "INSERT INTO memories (uid, kind, scope, subject, title, content, content_hash, metadata,
             origin, importance, pinned, created_at, updated_at, expires_at)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?12,?13)",
        params![
            uid,
            p.kind.as_str(),
            p.scope,
            p.subject,
            p.title,
            p.content,
            hash,
            metadata,
            p.origin.as_str(),
            f64::from(p.importance),
            p.pinned,
            now,
            p.expires_at
        ],
    )?;
    let id = tx.last_insert_rowid();
    if let Some((model, v)) = embedding {
        store_vector(tx, id, model, v)?;
    }
    let found = conflicts::detect(tx, id, now)?;
    let detail = p.origin.as_str();
    record_event(tx, now, "created", Some(&uid), Some(p.kind), Some(detail))?;
    if p.kind == MemoryKind::ShortTerm {
        crate::retention::enforce_short_term_cap(tx, cfg.max_short_term, now)?;
    }
    let (_, memory) = load_by_uid(tx, &uid)?.ok_or_else(|| MemoryError::NotFound(uid.clone()))?;
    Ok(AddOutcome::Created {
        memory: Box::new(memory),
        conflicts: found,
        redacted: p.redacted.clone(),
    })
}
