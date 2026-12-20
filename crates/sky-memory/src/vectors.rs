//! Keeping stored vectors in step with the active embedding model.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

use crate::engine::{embed_text, store_vector, MemoryEngine};
use crate::error::{MemoryError, Result};
use crate::search::embed_all;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReindexReport {
    pub embedded: u64,
    /// Vectors of other models that were removed.
    pub stale_removed: u64,
}

/// Where the embeddings of the engine stand.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingStatus {
    pub model: Option<String>,
    pub semantic: bool,
    pub up_to_date: u64,
    pub missing_or_stale: u64,
}

impl MemoryEngine {
    pub fn embedding_status(&self) -> Result<EmbeddingStatus> {
        let Some(e) = self.embedder() else {
            return Ok(EmbeddingStatus::default());
        };
        let mut st = EmbeddingStatus {
            model: Some(e.model_id().to_string()),
            semantic: e.is_semantic(),
            ..EmbeddingStatus::default()
        };
        for conn in [self.lock_mem(), self.lock_tmp()] {
            let (ok, total): (i64, i64) = conn.query_row(
                "SELECT
                    (SELECT COUNT(*) FROM memory_vectors v JOIN memories m ON m.id = v.memory_id
                     WHERE v.model = ?1 AND v.dim = ?2),
                    (SELECT COUNT(*) FROM memories)",
                rusqlite::params![e.model_id(), e.dim() as i64],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            st.up_to_date += ok as u64;
            st.missing_or_stale += (total - ok) as u64;
        }
        Ok(st)
    }

    /// Computes vectors for every memory that has none for the current
    /// embedder and removes vectors of other models. Safe to call again after
    /// a cancel. Requires vector search to be on.
    pub fn reindex_embeddings(
        &self,
        cancel: &AtomicBool,
        progress: &dyn Fn(u64, u64),
    ) -> Result<ReindexReport> {
        self.writable()?;
        let e = self.active_embedder().ok_or_else(|| {
            MemoryError::Invalid("vector search is off or no embedder is set".into())
        })?;
        let mut report = ReindexReport::default();
        let mut total_todo = 0u64;
        for conn in [self.lock_mem(), self.lock_tmp()] {
            let n: i64 = conn.query_row(
                "SELECT COUNT(*) FROM memories m WHERE NOT EXISTS (
                     SELECT 1 FROM memory_vectors v WHERE v.memory_id = m.id AND v.model = ?1 AND v.dim = ?2)",
                rusqlite::params![e.model_id(), e.dim() as i64],
                |r| r.get(0),
            )?;
            total_todo += n as u64;
        }
        for volatile in [false, true] {
            loop {
                if cancel.load(Ordering::Relaxed) {
                    return Err(MemoryError::Cancelled);
                }
                let batch: Vec<(i64, String)> = {
                    let conn = if volatile {
                        self.lock_tmp()
                    } else {
                        self.lock_mem()
                    };
                    let mut stmt = conn.prepare(
                        "SELECT m.id, m.title, m.content FROM memories m WHERE NOT EXISTS (
                             SELECT 1 FROM memory_vectors v WHERE v.memory_id = m.id AND v.model = ?1 AND v.dim = ?2)
                         ORDER BY m.id LIMIT 64",
                    )?;
                    let rows =
                        stmt.query_map(rusqlite::params![e.model_id(), e.dim() as i64], |r| {
                            Ok((
                                r.get::<_, i64>(0)?,
                                embed_text(&r.get::<_, String>(1)?, &r.get::<_, String>(2)?),
                            ))
                        })?;
                    rows.collect::<std::result::Result<_, _>>()?
                };
                if batch.is_empty() {
                    break;
                }
                let texts: Vec<String> = batch.iter().map(|(_, t)| t.clone()).collect();
                let vectors = embed_all(e.as_ref(), &texts)?;
                let mut conn = if volatile {
                    self.lock_tmp()
                } else {
                    self.lock_mem()
                };
                let tx = conn.transaction()?;
                for ((id, _), v) in batch.iter().zip(&vectors) {
                    tx.execute("DELETE FROM memory_vectors WHERE memory_id = ?1", [id])?;
                    store_vector(&tx, *id, e.model_id(), v)?;
                    report.embedded += 1;
                }
                tx.commit()?;
                progress(report.embedded, total_todo);
            }
            let conn = if volatile {
                self.lock_tmp()
            } else {
                self.lock_mem()
            };
            report.stale_removed += conn.execute(
                "DELETE FROM memory_vectors WHERE model != ?1 OR dim != ?2",
                rusqlite::params![e.model_id(), e.dim() as i64],
            )? as u64;
        }
        Ok(report)
    }
}
