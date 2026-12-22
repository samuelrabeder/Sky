//! Export, import and "forget everything".
//!
//! The export is one JSON file:
//!
//! ```json
//! { "format": "sky-memory-export", "version": 1, "exportedAt": 1766000000,
//!   "memories": [ { "uid": "…", "kind": "longTerm", "content": "…", … } ] }
//! ```
//!
//! Vectors are not exported (they depend on the embedding model and are
//! recomputed after an import). Temporary memories are never exported.
//!
//! Import is all-or-nothing at the database level (one transaction) and
//! item-by-item for content: every entry passes the same validation and
//! credential check as a new memory, entries that fail are skipped and
//! counted, and imported entries never overwrite newer local edits.

use std::io::{BufWriter, Write};
use std::path::Path;

use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::engine::{load_by_uid, record_event, MemoryEngine};
use crate::error::{MemoryError, Result};
use crate::model::*;
use crate::text;

pub const EXPORT_FORMAT: &str = "sky-memory-export";
pub const EXPORT_VERSION: u32 = 1;
/// Largest import file accepted.
pub const MAX_IMPORT_BYTES: u64 = 256 * 1024 * 1024;
const MAX_IMPORT_ITEMS: usize = 1_000_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ExportOptions {
    /// Only these kinds (default: all persistent kinds).
    pub kinds: Option<Vec<MemoryKind>>,
    pub include_superseded: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ImportMode {
    /// Entries with a known uid replace the local one only if they are newer.
    #[default]
    Merge,
    /// Entries with a known uid are skipped.
    SkipExisting,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub created: u64,
    pub updated: u64,
    pub skipped_existing: u64,
    pub skipped_duplicate: u64,
    pub skipped_sensitive: u64,
    pub skipped_invalid: u64,
    /// The first problems, for display.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportItem {
    uid: String,
    kind: MemoryKind,
    scope: String,
    subject: Option<String>,
    title: String,
    content: String,
    metadata: Value,
    origin: Origin,
    status: Status,
    superseded_by: Option<String>,
    importance: f32,
    pinned: bool,
    created_at: i64,
    updated_at: i64,
    expires_at: Option<i64>,
}

impl From<Memory> for ExportItem {
    fn from(m: Memory) -> Self {
        Self {
            uid: m.uid,
            kind: m.kind,
            scope: m.scope,
            subject: m.subject,
            title: m.title,
            content: m.content,
            metadata: m.metadata,
            origin: m.origin,
            status: m.status,
            superseded_by: m.superseded_by,
            importance: m.importance,
            pinned: m.pinned,
            created_at: m.created_at,
            updated_at: m.updated_at,
            expires_at: m.expires_at,
        }
    }
}

/// Lenient on input: only `kind` and `content` are required.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ImportItem {
    uid: Option<String>,
    kind: MemoryKind,
    content: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    title: String,
    #[serde(default = "empty_object")]
    metadata: Value,
    #[serde(default)]
    importance: Option<f32>,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    created_at: Option<i64>,
    #[serde(default)]
    updated_at: Option<i64>,
    #[serde(default)]
    expires_at: Option<i64>,
    #[serde(default)]
    status: Option<Status>,
    #[serde(default)]
    superseded_by: Option<String>,
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}

#[derive(Debug, Deserialize)]
struct ImportFile {
    format: String,
    version: u32,
    memories: Vec<ImportItem>,
}

/// What [`MemoryEngine::forget_all`] removes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ForgetOptions {
    /// Also remove the document index and the list of shared folders.
    pub documents: bool,
    /// Also delete all backup files (otherwise old data stays in them).
    pub backups: bool,
}

impl Default for ForgetOptions {
    fn default() -> Self {
        Self {
            documents: true,
            backups: true,
        }
    }
}

impl MemoryEngine {
    /// Writes every memory of the persistent tier to `path` (atomically:
    /// a temporary file is renamed over the target). Works while memory is
    /// off, so the user can always take their data out. Returns the count.
    pub fn export_to_path(&self, path: &Path, opts: &ExportOptions) -> Result<u64> {
        let tmp = path.with_extension("sky-export.partial");
        let result = (|| {
            let mut w = BufWriter::new(std::fs::File::create(&tmp)?);
            let count = self.export_to_writer(&mut w, opts)?;
            w.flush()?;
            w.get_ref().sync_all()?;
            drop(w);
            std::fs::rename(&tmp, path)?;
            Ok(count)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }

    /// Writes what [`export_to_path`](Self::export_to_path) writes to `w`,
    /// for callers that save it themselves.
    pub fn export_to_writer(&self, w: &mut impl Write, opts: &ExportOptions) -> Result<u64> {
        write!(
            w,
            "{{\"format\":\"{EXPORT_FORMAT}\",\"version\":{EXPORT_VERSION},\"exportedAt\":{},\"memories\":[",
            self.now()
        )?;
        let mut count = 0u64;
        let mut offset = 0usize;
        loop {
            let page = self.list(&ListFilter {
                kinds: Some(opts.kinds.clone().unwrap_or_else(|| {
                    MemoryKind::ALL
                        .into_iter()
                        .filter(|k| !k.is_volatile())
                        .collect()
                })),
                include_superseded: opts.include_superseded,
                offset,
                limit: 500,
                ..ListFilter::default()
            })?;
            if page.is_empty() {
                break;
            }
            offset += page.len();
            for m in page {
                if m.kind.is_volatile() {
                    continue;
                }
                if count > 0 {
                    w.write_all(b",")?;
                }
                serde_json::to_writer(&mut *w, &ExportItem::from(m))
                    .map_err(|e| MemoryError::Io(e.to_string()))?;
                count += 1;
            }
        }
        w.write_all(b"]}")?;
        Ok(count)
    }

    /// Reads an export file. Needs memory to be on. See the module docs.
    pub fn import_from_path(&self, path: &Path, mode: ImportMode) -> Result<ImportReport> {
        let cfg = self.require_enabled()?;
        self.writable()?;
        let meta = std::fs::metadata(path)?;
        if meta.len() > MAX_IMPORT_BYTES {
            return Err(MemoryError::Format(format!(
                "the file is larger than {} MB",
                MAX_IMPORT_BYTES / 1024 / 1024
            )));
        }
        let reader = std::io::BufReader::new(std::fs::File::open(path)?);
        let file: ImportFile = serde_json::from_reader(reader)
            .map_err(|e| MemoryError::Format(format!("not a Sky memory export: {e}")))?;
        if file.format != EXPORT_FORMAT {
            return Err(MemoryError::Format("not a Sky memory export".into()));
        }
        if file.version == 0 || file.version > EXPORT_VERSION {
            return Err(MemoryError::Format(format!(
                "export version {} is not supported by this Sky",
                file.version
            )));
        }
        if file.memories.len() > MAX_IMPORT_ITEMS {
            return Err(MemoryError::Format("too many entries".into()));
        }
        let now = self.now();
        let mut report = ImportReport::default();
        let problem = |report: &mut ImportReport, msg: String| {
            if report.problems.len() < 20 {
                report.problems.push(msg);
            }
        };
        let mut conn = self.lock_mem();
        let tx = conn.transaction()?;
        for (i, item) in file.memories.into_iter().enumerate() {
            if item.kind.is_volatile() {
                report.skipped_invalid += 1;
                problem(
                    &mut report,
                    format!("entry {}: temporary memories are not imported", i + 1),
                );
                continue;
            }
            let uid = item.uid.clone().filter(|u| {
                !u.is_empty()
                    && u.len() <= 64
                    && u.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            });
            let new = NewMemory {
                kind: item.kind,
                content: item.content.clone(),
                title: item.title.clone(),
                scope: item.scope.clone(),
                subject: item.subject.clone(),
                metadata: item.metadata.clone(),
                origin: Origin::Import,
                importance: item.importance,
                pinned: item.pinned,
                ..NewMemory::default()
            };
            let prepared = match self.prepare(new, &cfg) {
                Ok(p) => p,
                Err(MemoryError::Sensitive(kinds)) => {
                    report.skipped_sensitive += 1;
                    problem(
                        &mut report,
                        format!(
                            "entry {}: contains {}",
                            i + 1,
                            kinds
                                .iter()
                                .map(|k| k.name())
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    );
                    continue;
                }
                Err(e) => {
                    report.skipped_invalid += 1;
                    problem(&mut report, format!("entry {}: {e}", i + 1));
                    continue;
                }
            };
            let hash = text::content_hash(&prepared.content);
            let created = item
                .created_at
                .unwrap_or(now)
                .clamp(0, now.saturating_add(86_400));
            let updated = item
                .updated_at
                .unwrap_or(created)
                .clamp(0, now.saturating_add(86_400));
            let metadata =
                serde_json::to_string(&prepared.metadata).unwrap_or_else(|_| "{}".into());
            let status = item.status.unwrap_or(Status::Active);
            if let Some(uid) = &uid {
                if let Some((id, existing)) = load_by_uid(&tx, uid)? {
                    if mode == ImportMode::SkipExisting || existing.updated_at >= updated {
                        report.skipped_existing += 1;
                        continue;
                    }
                    tx.execute(
                        "UPDATE memories SET kind=?2, scope=?3, subject=?4, title=?5, content=?6,
                             content_hash=?7, metadata=?8, importance=?9, pinned=?10, updated_at=?11,
                             expires_at=?12, status=?13, superseded_by=?14 WHERE id=?1",
                        params![
                            id, prepared.kind.as_str(), prepared.scope, prepared.subject, prepared.title,
                            prepared.content, hash, metadata, f64::from(prepared.importance),
                            prepared.pinned, updated, item.expires_at, status.as_str(), item.superseded_by
                        ],
                    )?;
                    tx.execute("DELETE FROM memory_vectors WHERE memory_id = ?1", [id])?;
                    record_event(
                        &tx,
                        now,
                        "imported",
                        Some(uid),
                        Some(prepared.kind),
                        Some("updated"),
                    )?;
                    report.updated += 1;
                    continue;
                }
            }
            let duplicate: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM memories WHERE kind=?1 AND scope=?2 AND content_hash=?3 AND status='active' LIMIT 1",
                    params![prepared.kind.as_str(), prepared.scope, hash],
                    |r| r.get(0),
                )
                .optional()?;
            if duplicate.is_some() {
                report.skipped_duplicate += 1;
                continue;
            }
            let uid = uid.unwrap_or_else(|| uuid::Uuid::new_v4().simple().to_string());
            tx.execute(
                "INSERT INTO memories (uid, kind, scope, subject, title, content, content_hash, metadata,
                     origin, status, superseded_by, importance, pinned, created_at, updated_at, expires_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,'import',?9,?10,?11,?12,?13,?14,?15)",
                params![
                    uid, prepared.kind.as_str(), prepared.scope, prepared.subject, prepared.title,
                    prepared.content, hash, metadata, status.as_str(), item.superseded_by,
                    f64::from(prepared.importance), prepared.pinned, created, updated, item.expires_at
                ],
            )?;
            record_event(
                &tx,
                now,
                "imported",
                Some(&uid),
                Some(prepared.kind),
                Some("created"),
            )?;
            report.created += 1;
        }
        tx.commit()?;
        drop(conn);
        // Vectors for the new entries, when vector search is on.
        if self.active_embedder().is_some() {
            let _ = self.reindex_embeddings(&std::sync::atomic::AtomicBool::new(false), &|_, _| {});
        }
        Ok(report)
    }

    /// Deletes all memories, conflicts, audit events and (optionally) the
    /// document index and backups, then compacts the database so removed text
    /// does not linger in free pages. Settings stay. Works while memory is off.
    pub fn forget_all(&self, opts: &ForgetOptions) -> Result<()> {
        self.writable()?;
        for conn in [self.lock_mem(), self.lock_tmp()] {
            let mut conn = conn;
            let tx = conn.transaction()?;
            tx.execute("DELETE FROM memories", [])?;
            tx.execute("DELETE FROM memory_events", [])?;
            tx.execute(
                "INSERT INTO memories_fts (memories_fts) VALUES ('rebuild')",
                [],
            )?;
            tx.commit()?;
            conn.execute_batch("VACUUM")?;
            if !self.is_volatile() {
                let _ = conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
            }
        }
        if opts.documents {
            self.clear_documents()?;
        }
        if opts.backups {
            self.delete_backups()?;
        }
        Ok(())
    }
}
