//! Optional local RAG: an index of documents from folders the user shared.
//!
//! # Rules
//!
//! - Nothing is indexed until the user shares a folder
//!   ([`MemoryEngine::grant_folder`]) and turns `documentsEnabled` on.
//! - Every file is resolved with `sky-permissions`'s [`PathPolicy`] before it
//!   is opened: symlinks are not followed, the file must stay inside the shared
//!   folder, and credential stores (`.ssh`, `.env`, key files, browser
//!   profiles, Sky's own data, …) are refused.
//! - Chunks that contain credentials or similar values (see
//!   [`crate::sensitive`]) are not stored.
//! - Removing a folder deletes everything indexed from it.
//! - Retrieved text is framed as untrusted data before it can reach a model.
//! - The index lives in `documents.db`, separate from memories. It is a
//!   cache: it is not backed up and can be rebuilt.
//!
//! # Limits
//!
//! Files over 10 MB (PDF 50 MB, DOCX 30 MB), more than 50 000 files per run,
//! more than 24 directory levels, scanned PDFs without a text layer (no OCR),
//! encrypted PDFs, legacy `.doc`, `.xls`, `.ppt` and images are not indexed.

mod chunk;
mod extract;
mod helper;

pub use extract::Format;
pub use helper::{extract_helper_main, Extractor};

use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::{params, params_from_iter, types::Value as SqlValue, OptionalExtension};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sky_permissions::paths::PathPolicy;

use crate::embed::{dot_quantized, normalize, quantize};
use crate::engine::MemoryEngine;
use crate::error::{MemoryError, Result};
use crate::search::{embed_all, query_words, raw_text, text_score, vector_score, SearchMode, TopN};
use crate::sensitive;
use crate::text;

const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "target",
    "__pycache__",
    "venv",
    "site-packages",
    "dist",
    "build",
    ".git",
];
const MAX_CHUNKS_PER_FILE: usize = 20_000;
const CANDIDATES: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentFolder {
    pub id: i64,
    pub path: String,
    pub added_at: i64,
    pub last_indexed_at: Option<i64>,
    pub files: u64,
    pub chunks: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentFile {
    pub id: i64,
    pub folder_id: i64,
    pub rel_path: String,
    pub format: String,
    pub size: u64,
    /// `indexed`, `skipped` or `error`.
    pub status: String,
    pub note: Option<String>,
    pub chunks: u64,
    pub indexed_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct IndexOptions {
    pub max_files: usize,
    pub max_depth: usize,
    /// Re-read files even if size and modification time are unchanged.
    pub force: bool,
}

impl Default for IndexOptions {
    fn default() -> Self {
        Self {
            max_files: 50_000,
            max_depth: 24,
            force: false,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexReport {
    pub files_seen: u64,
    pub indexed: u64,
    pub unchanged: u64,
    pub removed: u64,
    pub skipped: u64,
    pub failed: u64,
    pub chunks_added: u64,
    pub chunks_skipped_sensitive: u64,
    pub cancelled: bool,
    /// The file limit was reached; the rest was not looked at.
    pub truncated: bool,
    /// The first few skipped or failed files and why.
    pub problems: Vec<String>,
}

impl IndexReport {
    fn problem(&mut self, rel: &str, why: &str) {
        if self.problems.len() < 50 {
            self.problems.push(format!("{rel}: {why}"));
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentStats {
    pub folders: u64,
    pub files: u64,
    pub chunks: u64,
    pub with_embedding: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DocumentQuery {
    pub text: String,
    pub folder_ids: Option<Vec<i64>>,
    pub limit: usize,
    pub min_score: f32,
    pub mode: SearchMode,
}

impl Default for DocumentQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            folder_ids: None,
            limit: 8,
            min_score: 0.05,
            mode: SearchMode::Hybrid,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentHit {
    pub chunk_id: i64,
    pub folder: String,
    pub file: String,
    pub format: String,
    pub loc: String,
    pub text: String,
    pub score: f32,
}

/// Retrieved document passages, ready for a prompt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentContext {
    /// Passages framed as untrusted file content; empty when nothing matched.
    pub text: String,
    pub sources: Vec<DocumentSource>,
    pub tokens: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentSource {
    pub file: String,
    pub loc: String,
    pub score: f32,
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn mtime_secs(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn rel_string(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

enum FileOutcome {
    Unchanged,
    Indexed { chunks: u64, sensitive_skipped: u64 },
    Skipped(String),
    Failed(String),
}

impl MemoryEngine {
    fn require_documents(&self) -> Result<crate::MemoryConfig> {
        let cfg = self.require_enabled()?;
        if !cfg.documents_enabled {
            return Err(MemoryError::DocumentsOff);
        }
        Ok(cfg)
    }

    /// How PDF files are read. Without a helper, PDFs are skipped.
    pub fn set_extractor(&self, extractor: Extractor) {
        *self.extractor.write().unwrap_or_else(|e| e.into_inner()) = extractor;
    }

    fn path_policy(&self, root: &Path) -> PathPolicy {
        let protected: Vec<PathBuf> = self.dir.iter().cloned().collect();
        PathPolicy::new(&[root.to_path_buf()], home_dir().as_deref(), &protected)
    }

    // ----- folders ----------------------------------------------------------

    /// Shares a folder with the document index. This is the explicit user
    /// action that allows indexing; call it only after the user chose the
    /// folder. Refuses drive roots, protected locations and folders that
    /// overlap an already shared one.
    pub fn grant_folder(&self, path: &Path) -> Result<DocumentFolder> {
        self.require_documents()?;
        self.writable()?;
        let canonical = sky_permissions::paths::canonicalize(path)
            .map_err(|e| MemoryError::Invalid(format!("the folder cannot be opened: {e}")))?;
        if !canonical.is_dir() {
            return Err(MemoryError::Invalid("that is not a folder".into()));
        }
        if canonical.parent().is_none() {
            return Err(MemoryError::Invalid(
                "a whole drive cannot be shared; choose a folder inside it".into(),
            ));
        }
        if let Some(reason) = self.path_policy(&canonical).sensitive(&canonical) {
            return Err(MemoryError::Invalid(format!(
                "that folder holds protected data ({reason}) and cannot be shared"
            )));
        }
        let existing = self.folders()?;
        for f in &existing {
            let other = Path::new(&f.path);
            if other == canonical {
                return Ok(f.clone());
            }
            if canonical.starts_with(other) {
                return Err(MemoryError::Invalid(format!(
                    "that folder is already covered by the shared folder {}",
                    f.path
                )));
            }
            if other.starts_with(&canonical) {
                return Err(MemoryError::Invalid(format!(
                    "that folder contains the shared folder {}; remove it first",
                    f.path
                )));
            }
        }
        let now = self.now();
        let key = canonical.to_string_lossy().into_owned();
        self.lock_docs().execute(
            "INSERT INTO doc_roots (path, added_at) VALUES (?1, ?2)",
            params![key, now],
        )?;
        self.folders()?
            .into_iter()
            .find(|f| f.path == key)
            .ok_or(MemoryError::NotFound(key))
    }

    /// Stops sharing a folder and deletes everything indexed from it.
    /// Works while memory is off.
    pub fn revoke_folder(&self, folder_id: i64) -> Result<()> {
        self.writable()?;
        let mut conn = self.lock_docs();
        let tx = conn.transaction()?;
        // Delete explicitly so the FTS triggers run for every chunk.
        tx.execute(
            "DELETE FROM doc_chunks WHERE file_id IN (SELECT id FROM doc_files WHERE root_id = ?1)",
            [folder_id],
        )?;
        let n = tx.execute("DELETE FROM doc_roots WHERE id = ?1", [folder_id])?;
        tx.commit()?;
        crate::engine::scrub_wal(&conn);
        if n == 0 {
            return Err(MemoryError::NotFound(format!("folder {folder_id}")));
        }
        Ok(())
    }

    pub fn folders(&self) -> Result<Vec<DocumentFolder>> {
        let conn = self.lock_docs();
        let mut stmt = conn.prepare(
            "SELECT r.id, r.path, r.added_at, r.last_indexed_at,
                    (SELECT COUNT(*) FROM doc_files f WHERE f.root_id = r.id AND f.status = 'indexed'),
                    (SELECT COALESCE(SUM(f.chunk_count), 0) FROM doc_files f WHERE f.root_id = r.id)
             FROM doc_roots r ORDER BY r.path",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(DocumentFolder {
                id: r.get(0)?,
                path: r.get(1)?,
                added_at: r.get(2)?,
                last_indexed_at: r.get(3)?,
                files: r.get::<_, i64>(4)? as u64,
                chunks: r.get::<_, i64>(5)? as u64,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Files of one folder with their status, so the user sees what was
    /// indexed and what was skipped and why.
    pub fn document_files(
        &self,
        folder_id: i64,
        offset: usize,
        limit: usize,
    ) -> Result<Vec<DocumentFile>> {
        let conn = self.lock_docs();
        let mut stmt = conn.prepare(
            "SELECT id, root_id, rel_path, format, size, status, note, chunk_count, indexed_at
             FROM doc_files WHERE root_id = ?1 ORDER BY rel_path LIMIT ?2 OFFSET ?3",
        )?;
        let rows = stmt.query_map(
            params![folder_id, limit.clamp(1, 1000) as i64, offset as i64],
            |r| {
                Ok(DocumentFile {
                    id: r.get(0)?,
                    folder_id: r.get(1)?,
                    rel_path: r.get(2)?,
                    format: r.get(3)?,
                    size: r.get::<_, i64>(4)? as u64,
                    status: r.get(5)?,
                    note: r.get(6)?,
                    chunks: r.get::<_, i64>(7)? as u64,
                    indexed_at: r.get(8)?,
                })
            },
        )?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn document_stats(&self) -> Result<DocumentStats> {
        let conn = self.lock_docs();
        Ok(DocumentStats {
            folders: conn.query_row("SELECT COUNT(*) FROM doc_roots", [], |r| r.get::<_, i64>(0))?
                as u64,
            files: conn.query_row(
                "SELECT COUNT(*) FROM doc_files WHERE status='indexed'",
                [],
                |r| r.get::<_, i64>(0),
            )? as u64,
            chunks: conn.query_row("SELECT COUNT(*) FROM doc_chunks", [], |r| {
                r.get::<_, i64>(0)
            })? as u64,
            with_embedding: conn.query_row("SELECT COUNT(*) FROM doc_vectors", [], |r| {
                r.get::<_, i64>(0)
            })? as u64,
        })
    }

    /// Removes every shared folder and the whole index.
    pub fn clear_documents(&self) -> Result<()> {
        self.writable()?;
        let mut conn = self.lock_docs();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM doc_chunks", [])?;
        tx.execute("DELETE FROM doc_roots", [])?;
        tx.execute(
            "INSERT INTO doc_chunks_fts (doc_chunks_fts) VALUES ('rebuild')",
            [],
        )?;
        tx.commit()?;
        conn.execute_batch("VACUUM")?;
        crate::engine::scrub_wal(&conn);
        Ok(())
    }

    // ----- indexing ---------------------------------------------------------

    /// Indexes (or updates) one shared folder. Per-file work is committed
    /// separately, so cancelling or crashing keeps everything finished so far
    /// and the next run continues where this one stopped.
    pub fn index_folder(
        &self,
        folder_id: i64,
        opts: &IndexOptions,
        cancel: &AtomicBool,
        progress: &dyn Fn(&IndexReport),
    ) -> Result<IndexReport> {
        self.require_documents()?;
        self.writable()?;
        let folder = self
            .folders()?
            .into_iter()
            .find(|f| f.id == folder_id)
            .ok_or_else(|| MemoryError::NotFound(format!("folder {folder_id}")))?;
        let root = PathBuf::from(&folder.path);
        match sky_permissions::paths::canonicalize(&root) {
            Ok(c) if c == root => {}
            Ok(_) => {
                return Err(MemoryError::Invalid(
                    "the shared folder now resolves somewhere else; share it again".into(),
                ))
            }
            Err(e) => {
                return Err(MemoryError::Invalid(format!(
                    "the shared folder cannot be opened: {e}"
                )))
            }
        }
        let policy = self.path_policy(&root);
        let mut report = IndexReport::default();
        let mut seen: HashSet<String> = HashSet::new();
        let mut walk_complete = true;
        let mut stack: Vec<(PathBuf, usize)> = vec![(root.clone(), 0)];
        'walk: while let Some((dir, depth)) = stack.pop() {
            let mut entries: Vec<_> = match std::fs::read_dir(&dir) {
                Ok(rd) => rd.flatten().collect(),
                Err(e) => {
                    walk_complete = false;
                    report.problem(
                        &rel_string(&root, &dir),
                        &format!("cannot read folder: {e}"),
                    );
                    continue;
                }
            };
            entries.sort_by_key(|e| e.file_name());
            for entry in entries {
                if cancel.load(Ordering::Relaxed) {
                    report.cancelled = true;
                    walk_complete = false;
                    break 'walk;
                }
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                let Ok(ft) = entry.file_type() else { continue };
                if ft.is_symlink() {
                    report.skipped += 1;
                    continue;
                }
                if ft.is_dir() {
                    if name.starts_with('.')
                        || SKIP_DIRS.contains(&name.as_str())
                        || depth >= opts.max_depth
                    {
                        continue;
                    }
                    stack.push((path, depth + 1));
                    continue;
                }
                if !ft.is_file() || name.starts_with('.') {
                    continue;
                }
                let Some(format) = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .and_then(Format::from_extension)
                else {
                    continue;
                };
                report.files_seen += 1;
                if report.files_seen as usize > opts.max_files {
                    report.truncated = true;
                    walk_complete = false;
                    break 'walk;
                }
                let rel = rel_string(&root, &path);
                seen.insert(rel.clone());
                match self.index_file(folder_id, &policy, &path, &rel, format, opts.force) {
                    Ok(FileOutcome::Unchanged) => report.unchanged += 1,
                    Ok(FileOutcome::Indexed {
                        chunks,
                        sensitive_skipped,
                    }) => {
                        report.indexed += 1;
                        report.chunks_added += chunks;
                        report.chunks_skipped_sensitive += sensitive_skipped;
                    }
                    Ok(FileOutcome::Skipped(why)) => {
                        report.skipped += 1;
                        report.problem(&rel, &why);
                    }
                    Ok(FileOutcome::Failed(why)) => {
                        report.failed += 1;
                        report.problem(&rel, &why);
                    }
                    Err(e) => return Err(e),
                }
                if (report.files_seen & 15) == 0 {
                    progress(&report);
                }
            }
        }
        if walk_complete {
            report.removed = self.remove_missing(folder_id, &seen)?;
        }
        self.lock_docs().execute(
            "UPDATE doc_roots SET last_indexed_at = ?2 WHERE id = ?1",
            params![folder_id, self.now()],
        )?;
        progress(&report);
        Ok(report)
    }

    fn remove_missing(&self, folder_id: i64, seen: &HashSet<String>) -> Result<u64> {
        let mut conn = self.lock_docs();
        let stored: Vec<(i64, String)> = {
            let mut stmt = conn.prepare("SELECT id, rel_path FROM doc_files WHERE root_id = ?1")?;
            let rows = stmt.query_map([folder_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let gone: Vec<i64> = stored
            .into_iter()
            .filter(|(_, rel)| !seen.contains(rel))
            .map(|(id, _)| id)
            .collect();
        let tx = conn.transaction()?;
        for id in &gone {
            tx.execute("DELETE FROM doc_chunks WHERE file_id = ?1", [id])?;
            tx.execute("DELETE FROM doc_files WHERE id = ?1", [id])?;
        }
        tx.commit()?;
        if !gone.is_empty() {
            crate::engine::scrub_wal(&conn);
        }
        Ok(gone.len() as u64)
    }

    fn index_file(
        &self,
        folder_id: i64,
        policy: &PathPolicy,
        path: &Path,
        rel: &str,
        format: Format,
        force: bool,
    ) -> Result<FileOutcome> {
        let meta = match std::fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) => {
                return Ok(FileOutcome::Failed(format!(
                    "cannot read file information: {e}"
                )))
            }
        };
        let (size, mtime) = (meta.len(), mtime_secs(&meta));
        let existing: Option<(i64, i64, i64, String, String)> = self
            .lock_docs()
            .query_row(
                "SELECT id, size, mtime, content_hash, status FROM doc_files WHERE root_id = ?1 AND rel_path = ?2",
                params![folder_id, rel],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .optional()?;
        if let Some((_, s, m, _, status)) = &existing {
            if !force && *s == size as i64 && *m == mtime && status != "skipped" {
                return Ok(FileOutcome::Unchanged);
            }
        }
        let record = |status: &str, note: &str, hash: &str| -> Result<()> {
            let mut conn = self.lock_docs();
            let tx = conn.transaction()?;
            if let Some((id, ..)) = &existing {
                tx.execute("DELETE FROM doc_chunks WHERE file_id = ?1", [id])?;
                tx.execute("DELETE FROM doc_files WHERE id = ?1", [id])?;
            }
            tx.execute(
                "INSERT INTO doc_files (root_id, rel_path, format, size, mtime, content_hash, status, note, chunk_count, indexed_at)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,0,?9)",
                params![folder_id, rel, format.as_str(), size as i64, mtime, hash, status, note, self.now()],
            )?;
            tx.commit()?;
            Ok(())
        };
        let resolved = match policy.resolve_existing(path) {
            Ok(p) => p,
            Err(e) => {
                let why = e.to_string();
                record("skipped", &why, "")?;
                return Ok(FileOutcome::Skipped(why));
            }
        };
        if size > format.max_bytes() {
            let why = format!("larger than {} MB", format.max_bytes() / 1024 / 1024);
            record("skipped", &why, "")?;
            return Ok(FileOutcome::Skipped(why));
        }
        if format == Format::Pdf && !self.extractor_available() {
            let why = "PDF support needs the isolated extractor, which is not set up".to_string();
            record("skipped", &why, "")?;
            return Ok(FileOutcome::Skipped(why));
        }
        // Open, then check again that what we opened is the file we vetted.
        let mut file = match std::fs::File::open(&resolved) {
            Ok(f) => f,
            Err(e) => return Ok(FileOutcome::Failed(format!("cannot open: {e}"))),
        };
        match file.metadata() {
            Ok(m) if m.is_file() => {}
            _ => return Ok(FileOutcome::Skipped("not a regular file".into())),
        }
        if policy.resolve_existing(path).ok().as_deref() != Some(resolved.as_path()) {
            return Ok(FileOutcome::Skipped(
                "the file changed while it was being opened".into(),
            ));
        }
        let mut bytes = Vec::new();
        if let Err(e) = (&mut file)
            .take(format.max_bytes() + 1)
            .read_to_end(&mut bytes)
        {
            return Ok(FileOutcome::Failed(format!("read error: {e}")));
        }
        if bytes.len() as u64 > format.max_bytes() {
            let why = format!("larger than {} MB", format.max_bytes() / 1024 / 1024);
            record("skipped", &why, "")?;
            return Ok(FileOutcome::Skipped(why));
        }
        let hash = crate::text::hex(&Sha256::digest(&bytes));
        if let Some((id, _, _, old_hash, status)) = &existing {
            if !force && *old_hash == hash && status == "indexed" {
                self.lock_docs().execute(
                    "UPDATE doc_files SET size = ?2, mtime = ?3 WHERE id = ?1",
                    params![id, size as i64, mtime],
                )?;
                return Ok(FileOutcome::Unchanged);
            }
        }
        let extracted = if format == Format::Pdf {
            self.run_pdf_extractor(&bytes)
        } else {
            extract::sections(format, &bytes)
        };
        drop(bytes);
        let sections = match extracted {
            Ok(s) => s,
            Err(why) => {
                record("error", &why, &hash)?;
                return Ok(FileOutcome::Failed(why));
            }
        };
        let mut sensitive_skipped = 0u64;
        let mut chunks: Vec<chunk::Section> = Vec::with_capacity(sections.len());
        for s in sections {
            if s.text.trim().is_empty() {
                continue;
            }
            if !sensitive::scan(&s.text).is_empty() {
                sensitive_skipped += 1;
                continue;
            }
            if chunks.len() >= MAX_CHUNKS_PER_FILE {
                break;
            }
            chunks.push(s);
        }
        let embeddings = self.embed_chunks(&chunks);
        let mut conn = self.lock_docs();
        let tx = conn.transaction()?;
        if let Some((id, ..)) = &existing {
            tx.execute("DELETE FROM doc_chunks WHERE file_id = ?1", [id])?;
            tx.execute("DELETE FROM doc_files WHERE id = ?1", [id])?;
        }
        let note = (sensitive_skipped > 0)
            .then(|| format!("{sensitive_skipped} passage(s) with credentials were not stored"));
        tx.execute(
            "INSERT INTO doc_files (root_id, rel_path, format, size, mtime, content_hash, status, note, chunk_count, indexed_at)
             VALUES (?1,?2,?3,?4,?5,?6,'indexed',?7,?8,?9)",
            params![
                folder_id, rel, format.as_str(), size as i64, mtime, hash, note, chunks.len() as i64, self.now()
            ],
        )?;
        let file_id = tx.last_insert_rowid();
        for (i, c) in chunks.iter().enumerate() {
            tx.execute(
                "INSERT INTO doc_chunks (file_id, ord, loc, text) VALUES (?1,?2,?3,?4)",
                params![file_id, i as i64, c.loc, c.text],
            )?;
            if let Some((model, vectors)) = &embeddings {
                let q = quantize(&vectors[i]);
                tx.execute(
                    "INSERT INTO doc_vectors (chunk_id, model, dim, scale, vec) VALUES (?1,?2,?3,?4,?5)",
                    params![tx.last_insert_rowid(), model, vectors[i].len() as i64, f64::from(q.scale), q.bytes],
                )?;
            }
        }
        tx.commit()?;
        Ok(FileOutcome::Indexed {
            chunks: chunks.len() as u64,
            sensitive_skipped,
        })
    }

    fn embed_chunks(&self, chunks: &[chunk::Section]) -> Option<(String, Vec<Vec<f32>>)> {
        let e = self.active_embedder()?;
        let texts: Vec<String> = chunks.iter().map(|c| c.text.clone()).collect();
        embed_all(e.as_ref(), &texts)
            .ok()
            .map(|v| (e.model_id().to_string(), v))
    }

    // ----- search -----------------------------------------------------------

    /// Searches the document index.
    pub fn search_documents(&self, q: &DocumentQuery) -> Result<Vec<DocumentHit>> {
        self.require_documents()?;
        if q.text.trim().is_empty() {
            return Ok(Vec::new());
        }
        let conn = self.lock_docs();
        let (folder_sql, folder_args): (String, Vec<SqlValue>) = match &q.folder_ids {
            Some(ids) if !ids.is_empty() => (
                format!(" AND f.root_id IN ({})", vec!["?"; ids.len()].join(",")),
                ids.iter().map(|i| SqlValue::Integer(*i)).collect(),
            ),
            Some(_) => (" AND 0".into(), Vec::new()),
            None => (String::new(), Vec::new()),
        };
        let mut scores: HashMap<i64, (Option<f32>, Option<f32>)> = HashMap::new();
        let words = query_words(&q.text);
        if q.mode != SearchMode::Vector {
            if let Some(fts) = text::fts_query(&q.text) {
                let sql = format!(
                    "SELECT c.id, bm25(doc_chunks_fts), c.text FROM doc_chunks_fts
                     JOIN doc_chunks c ON c.id = doc_chunks_fts.rowid
                     JOIN doc_files f ON f.id = c.file_id
                     WHERE doc_chunks_fts MATCH ? {folder_sql} ORDER BY rank LIMIT {CANDIDATES}"
                );
                let mut args = vec![SqlValue::Text(fts)];
                args.extend(folder_args.iter().cloned());
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args.iter()), |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, f64>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?;
                let found: Vec<(i64, f32, String)> = rows
                    .map(|r| r.map(|(id, bm25, text)| (id, raw_text(bm25), text)))
                    .collect::<std::result::Result<_, _>>()?;
                let max_raw = found.iter().map(|f| f.1).fold(0.0f32, f32::max);
                for (id, raw, text) in found {
                    scores.entry(id).or_default().0 = Some(text_score(raw, max_raw, &words, &text));
                }
            }
        }
        let mut weight = 0.4f32;
        if q.mode != SearchMode::Text {
            if let Some(e) = self.active_embedder() {
                if let Ok(v) = self.embed_one(e.as_ref(), &q.text) {
                    let semantic = e.is_semantic();
                    let floor = if semantic { 0.30 } else { 0.15 };
                    weight = if semantic { 0.6 } else { 0.4 };
                    let mut unit = v;
                    normalize(&mut unit);
                    let sql = format!(
                        "SELECT v.chunk_id, v.scale, v.vec FROM doc_vectors v
                         JOIN doc_chunks c ON c.id = v.chunk_id JOIN doc_files f ON f.id = c.file_id
                         WHERE v.model = ? AND v.dim = ? {folder_sql}"
                    );
                    let mut args = vec![
                        SqlValue::Text(e.model_id().to_string()),
                        SqlValue::Integer(unit.len() as i64),
                    ];
                    args.extend(folder_args.iter().cloned());
                    let mut stmt = conn.prepare(&sql)?;
                    let mut rows = stmt.query(params_from_iter(args.iter()))?;
                    let mut top = TopN::new(CANDIDATES);
                    while let Some(row) = rows.next()? {
                        let id: i64 = row.get(0)?;
                        let scale: f64 = row.get(1)?;
                        let blob = row.get_ref(2)?.as_blob()?;
                        top.push(dot_quantized(&unit, scale as f32, blob), id);
                    }
                    for (cos, id) in top.into_sorted() {
                        scores.entry(id).or_default().1 = Some(vector_score(cos, floor));
                    }
                }
            }
        }
        let mut ranked: Vec<(i64, f32)> = scores
            .into_iter()
            .map(|(id, (t, v))| {
                let s = match (t, v) {
                    (Some(t), Some(v)) => weight * v + (1.0 - weight) * t,
                    (Some(x), None) | (None, Some(x)) => x,
                    (None, None) => 0.0,
                };
                (id, s)
            })
            .filter(|(_, s)| *s >= q.min_score)
            .collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        ranked.truncate(q.limit.clamp(1, 50));
        let mut out = Vec::with_capacity(ranked.len());
        for (id, score) in ranked {
            let hit = conn
                .query_row(
                    "SELECT r.path, f.rel_path, f.format, c.loc, c.text FROM doc_chunks c
                     JOIN doc_files f ON f.id = c.file_id JOIN doc_roots r ON r.id = f.root_id
                     WHERE c.id = ?1",
                    [id],
                    |r| {
                        Ok(DocumentHit {
                            chunk_id: id,
                            folder: r.get(0)?,
                            file: r.get(1)?,
                            format: r.get(2)?,
                            loc: r.get(3)?,
                            text: r.get(4)?,
                            score,
                        })
                    },
                )
                .optional()?;
            out.extend(hit);
        }
        Ok(out)
    }

    /// Passages for a prompt, within `token_budget`, framed as untrusted
    /// file content.
    pub fn document_context(
        &self,
        query: &str,
        token_budget: usize,
        max_chunks: usize,
    ) -> Result<DocumentContext> {
        let hits = self.search_documents(&DocumentQuery {
            text: query.to_string(),
            limit: max_chunks.clamp(1, 20),
            ..DocumentQuery::default()
        })?;
        let mut body = String::new();
        let mut sources = Vec::new();
        let mut spent = 0usize;
        for h in hits {
            let entry = format!("[{} — {}]\n{}\n\n", h.file, h.loc, h.text);
            let cost = text::estimate_tokens(&entry);
            if spent + cost > token_budget.max(100) {
                continue;
            }
            spent += cost;
            body.push_str(&entry);
            sources.push(DocumentSource {
                file: h.file,
                loc: h.loc,
                score: h.score,
            });
        }
        if sources.is_empty() {
            return Ok(DocumentContext {
                text: String::new(),
                sources,
                tokens: 0,
            });
        }
        Ok(DocumentContext {
            text: sky_permissions::untrusted::frame(
                sky_permissions::untrusted::Source::File,
                body.trim_end(),
            ),
            sources,
            tokens: spent,
        })
    }

    /// Computes vectors for chunks that have none for the current embedder
    /// and removes vectors of other models.
    pub fn reindex_document_embeddings(
        &self,
        cancel: &AtomicBool,
        progress: &dyn Fn(u64, u64),
    ) -> Result<u64> {
        self.writable()?;
        let e = self.active_embedder().ok_or_else(|| {
            MemoryError::Invalid("vector search is off or no embedder is set".into())
        })?;
        let todo: i64 = self.lock_docs().query_row(
            "SELECT COUNT(*) FROM doc_chunks c WHERE NOT EXISTS (
                 SELECT 1 FROM doc_vectors v WHERE v.chunk_id = c.id AND v.model = ?1 AND v.dim = ?2)",
            params![e.model_id(), e.dim() as i64],
            |r| r.get(0),
        )?;
        let mut done = 0u64;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(MemoryError::Cancelled);
            }
            let batch: Vec<(i64, String)> = {
                let conn = self.lock_docs();
                let mut stmt = conn.prepare(
                    "SELECT c.id, c.text FROM doc_chunks c WHERE NOT EXISTS (
                         SELECT 1 FROM doc_vectors v WHERE v.chunk_id = c.id AND v.model = ?1 AND v.dim = ?2)
                     ORDER BY c.id LIMIT 64",
                )?;
                let rows = stmt.query_map(params![e.model_id(), e.dim() as i64], |r| {
                    Ok((r.get(0)?, r.get(1)?))
                })?;
                rows.collect::<std::result::Result<_, _>>()?
            };
            if batch.is_empty() {
                break;
            }
            let texts: Vec<String> = batch.iter().map(|(_, t)| t.clone()).collect();
            let vectors = embed_all(e.as_ref(), &texts)?;
            let mut conn = self.lock_docs();
            let tx = conn.transaction()?;
            for ((id, _), v) in batch.iter().zip(&vectors) {
                let q = quantize(v);
                tx.execute(
                    "INSERT OR REPLACE INTO doc_vectors (chunk_id, model, dim, scale, vec) VALUES (?1,?2,?3,?4,?5)",
                    params![id, e.model_id(), v.len() as i64, f64::from(q.scale), q.bytes],
                )?;
                done += 1;
            }
            tx.commit()?;
            progress(done, todo as u64);
        }
        self.lock_docs().execute(
            "DELETE FROM doc_vectors WHERE model != ?1 OR dim != ?2",
            params![e.model_id(), e.dim() as i64],
        )?;
        Ok(done)
    }
}
