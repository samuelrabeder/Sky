//! Retention: user-defined lifetimes per kind, explicit expiry dates and the
//! short-term cap.
//!
//! A memory is deleted when it is not pinned and either its own `expiresAt`
//! has passed or it is older than the retention of its kind. Age counts from
//! the last edit (`updatedAt`); merely recalling a memory does not extend it.
//! Pinned memories are never deleted automatically.

use std::collections::BTreeMap;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::engine::{record_event, MemoryEngine};
use crate::error::Result;
use crate::model::MemoryKind;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PurgeReport {
    pub deleted: BTreeMap<MemoryKind, u64>,
}

impl PurgeReport {
    pub fn total(&self) -> u64 {
        self.deleted.values().sum()
    }
}

impl MemoryEngine {
    /// Deletes expired memories. Runs when the engine opens and should run
    /// periodically (see [`MemoryEngine::maintenance`]). Works while memory
    /// is off: a retention period is a promise to delete.
    pub fn purge_expired(&self) -> Result<PurgeReport> {
        if self.read_only_reason().is_some() {
            return Ok(PurgeReport::default());
        }
        let cfg = self.config();
        let now = self.now();
        let mut report = PurgeReport::default();
        // Batches release the connection lock in between, so a large purge
        // never blocks reads and writes for its whole duration.
        loop {
            let mut batch = PurgeReport::default();
            purge_conn(&mut self.lock_mem(), &cfg.retention_days, now, &mut batch)?;
            let done = batch.total() < PURGE_BATCH;
            merge(&mut report, batch);
            if done {
                break;
            }
        }
        purge_conn(&mut self.lock_tmp(), &cfg.retention_days, now, &mut report)?;
        Ok(report)
    }
}

/// Memories deleted per transaction and lock hold.
const PURGE_BATCH: u64 = 500;

fn merge(into: &mut PurgeReport, from: PurgeReport) {
    for (kind, n) in from.deleted {
        *into.deleted.entry(kind).or_default() += n;
    }
}

fn purge_conn(
    conn: &mut Connection,
    retention: &BTreeMap<MemoryKind, Option<u32>>,
    now: i64,
    report: &mut PurgeReport,
) -> Result<()> {
    let mut clauses = vec!["(expires_at IS NOT NULL AND expires_at <= ?1)".to_string()];
    let mut cutoffs: Vec<(MemoryKind, i64)> = Vec::new();
    for (kind, days) in retention {
        if let Some(days) = days {
            let cutoff = now.saturating_sub(i64::from(*days) * 86_400);
            clauses.push(format!(
                "(kind = '{}' AND updated_at <= {cutoff})",
                kind.as_str()
            ));
            cutoffs.push((*kind, cutoff));
        }
    }
    let sql = format!(
        "SELECT id, uid, kind FROM memories WHERE pinned = 0 AND ({}) LIMIT {PURGE_BATCH}",
        clauses.join(" OR ")
    );
    let victims: Vec<(i64, String, String)> = {
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params![now], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        rows.collect::<std::result::Result<_, _>>()?
    };
    if victims.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction()?;
    for (id, uid, kind) in &victims {
        tx.execute("DELETE FROM memories WHERE id = ?1", [id])?;
        let kind = MemoryKind::parse(kind);
        record_event(&tx, now, "expired", Some(uid), kind, None)?;
        if let Some(kind) = kind {
            *report.deleted.entry(kind).or_default() += 1;
        }
    }
    tx.commit()?;
    crate::engine::scrub_wal(conn);
    Ok(())
}

/// Deletes the oldest unpinned short-term memories beyond `max`.
pub(crate) fn enforce_short_term_cap(conn: &Connection, max: u32, now: i64) -> Result<()> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM memories WHERE kind = 'shortTerm' AND pinned = 0",
        [],
        |r| r.get(0),
    )?;
    let excess = count - i64::from(max);
    if excess <= 0 {
        return Ok(());
    }
    let victims: Vec<(i64, String)> = {
        let mut stmt = conn.prepare(
            "SELECT id, uid FROM memories WHERE kind = 'shortTerm' AND pinned = 0
             ORDER BY updated_at ASC, id ASC LIMIT ?1",
        )?;
        let rows = stmt.query_map([excess], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<std::result::Result<_, _>>()?
    };
    for (id, uid) in victims {
        conn.execute("DELETE FROM memories WHERE id = ?1", [id])?;
        record_event(
            conn,
            now,
            "evicted",
            Some(&uid),
            Some(MemoryKind::ShortTerm),
            None,
        )?;
    }
    Ok(())
}
