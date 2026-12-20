//! Duplicate and conflict detection.
//!
//! Two memories relate in one of three ways:
//! - *duplicate*: same content after normalisation, or nearly the same words
//!   (Jaccard ≥ 0.8 over topic words) with the same negations and numbers;
//! - *conflict*: same kind, scope and `subject` but different content, or
//!   nearly the same words (Jaccard ≥ 0.5) where a negation or a number
//!   differs ("I like tea" vs "I do not like tea", "meeting at 10" vs "at 11");
//! - unrelated.
//!
//! Candidates come from the full-text index (memories sharing at least one
//! topic word), so detection stays fast with large stores but cannot find
//! paraphrases that share no word. These are heuristics: a reported conflict
//! is a question for the user, never an automatic decision.

use std::collections::HashSet;

use rusqlite::{params, Connection, OptionalExtension};

use crate::engine::{load_by_uid, record_event, MemoryEngine};
use crate::error::{MemoryError, Result};
use crate::model::*;
use crate::text;

const NEGATIONS: &[&str] = &[
    "not", "no", "never", "nicht", "kein", "keine", "keinen", "keiner", "nie", "niemals", "ohne",
    "without", "cannot", "nobody", "nothing", "nichts", "none", "nein",
];
const DUPLICATE_JACCARD: f32 = 0.8;
const CONFLICT_JACCARD: f32 = 0.5;
const VECTOR_DUPLICATE: f32 = 0.95;
const CANDIDATES: i64 = 25;

struct Signature {
    words: HashSet<String>,
    negations: HashSet<String>,
    numbers: HashSet<String>,
}

fn signature(t: &str) -> Signature {
    let t = t
        .to_lowercase()
        .replace("n't", " not")
        .replace("n\u{2019}t", " not");
    let mut words = HashSet::new();
    let mut negations = HashSet::new();
    let mut numbers = HashSet::new();
    for tok in text::tokens(&t) {
        if NEGATIONS.contains(&tok.as_str()) {
            negations.insert(tok);
        } else if tok.chars().any(|c| c.is_ascii_digit()) {
            numbers.insert(tok);
        } else if !text::is_stopword(&tok) {
            words.insert(tok);
        }
    }
    Signature {
        words,
        negations,
        numbers,
    }
}

#[derive(Debug, PartialEq)]
pub(crate) enum Relation {
    Duplicate(f32),
    Conflict,
    Unrelated,
}

pub(crate) fn compare(a: &str, b: &str) -> Relation {
    let (sa, sb) = (signature(a), signature(b));
    let jac = text::jaccard(&sa.words, &sb.words);
    let same_facts = sa.negations == sb.negations && sa.numbers == sb.numbers;
    if jac >= DUPLICATE_JACCARD && same_facts && sa.words.len().max(sb.words.len()) >= 2 {
        Relation::Duplicate(jac)
    } else if jac >= CONFLICT_JACCARD && !same_facts {
        Relation::Conflict
    } else {
        Relation::Unrelated
    }
}

/// The `k` rarest of `words` that occur in the index at all, by document
/// count. Candidate lookups use these instead of every word: common words
/// match most of the store and would make every insert scan it.
pub(crate) fn rarest_words(conn: &Connection, words: &[String], k: usize) -> Result<Vec<String>> {
    let mut stmt = conn.prepare_cached("SELECT doc FROM memories_vocab WHERE term = ?1")?;
    let mut counted: Vec<(i64, &String)> = Vec::new();
    for w in words.iter().take(32) {
        if let Some(doc) = stmt.query_row([w], |r| r.get::<_, i64>(0)).optional()? {
            counted.push((doc, w));
        }
    }
    counted.sort();
    Ok(counted
        .into_iter()
        .take(k)
        .map(|(_, w)| w.clone())
        .collect())
}

/// Finds an active memory of the same kind and scope that says the same.
pub(crate) fn find_duplicate(
    conn: &Connection,
    kind: MemoryKind,
    scope: &str,
    hash: &str,
    content: &str,
    embedding: Option<&(String, Vec<f32>)>,
) -> Result<Option<(String, f32)>> {
    if let Some(uid) = conn
        .query_row(
            "SELECT uid FROM memories WHERE kind = ?1 AND scope = ?2 AND content_hash = ?3
             AND status = 'active' LIMIT 1",
            params![kind.as_str(), scope, hash],
            |r| r.get::<_, String>(0),
        )
        .optional()?
    {
        return Ok(Some((uid, 1.0)));
    }
    let words = rarest_words(conn, &text::content_words(content), 4)?;
    let Some(query) = text::fts_any(&words) else {
        return Ok(None);
    };
    let mut stmt = conn.prepare_cached(
        "SELECT m.id, m.uid, m.content FROM memories_fts f JOIN memories m ON m.id = f.rowid
         WHERE memories_fts MATCH ?1 AND m.kind = ?2 AND m.scope = ?3 AND m.status = 'active'
         ORDER BY f.rank LIMIT ?4",
    )?;
    let rows = stmt.query_map(params![query, kind.as_str(), scope, CANDIDATES], |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    let mine = signature(content);
    for row in rows {
        let (id, uid, other) = row?;
        if let Relation::Duplicate(sim) = compare(content, &other) {
            return Ok(Some((uid, sim)));
        }
        if let Some((model, v)) = embedding {
            let so = signature(&other);
            if so.negations == mine.negations && so.numbers == mine.numbers {
                if let Some(sim) = stored_similarity(conn, id, model, v)? {
                    if sim >= VECTOR_DUPLICATE {
                        return Ok(Some((uid, sim)));
                    }
                }
            }
        }
    }
    Ok(None)
}

fn stored_similarity(conn: &Connection, id: i64, model: &str, v: &[f32]) -> Result<Option<f32>> {
    let row: Option<(f64, Vec<u8>, i64)> = conn
        .query_row(
            "SELECT scale, vec, dim FROM memory_vectors WHERE memory_id = ?1 AND model = ?2",
            params![id, model],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    Ok(row.and_then(|(scale, bytes, dim)| {
        if dim as usize != v.len() {
            return None;
        }
        let mut unit = v.to_vec();
        crate::embed::normalize(&mut unit);
        Some(crate::embed::dot_quantized(&unit, scale as f32, &bytes))
    }))
}

/// Records conflicts between memory `id` and the others; returns the new ones.
/// Temporary memories are never checked.
pub(crate) fn detect(conn: &Connection, id: i64, now: i64) -> Result<Vec<Conflict>> {
    let (uid, kind, scope, subject, content, hash): (
        String,
        String,
        String,
        Option<String>,
        String,
        String,
    ) = conn.query_row(
        "SELECT uid, kind, scope, subject, content, content_hash FROM memories WHERE id = ?1",
        [id],
        |r| {
            Ok((
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            ))
        },
    )?;
    if kind == MemoryKind::Temporary.as_str() {
        return Ok(Vec::new());
    }
    let mut found: Vec<(i64, ConflictReason)> = Vec::new();
    if let Some(subject) = &subject {
        let mut stmt = conn.prepare_cached(
            "SELECT id FROM memories WHERE id != ?1 AND kind = ?2 AND scope = ?3 AND subject = ?4
             AND status = 'active' AND content_hash != ?5",
        )?;
        let ids = stmt.query_map(params![id, kind, scope, subject, hash], |r| {
            r.get::<_, i64>(0)
        })?;
        for other in ids {
            found.push((other?, ConflictReason::SameSubject));
        }
    }
    let words = rarest_words(conn, &text::content_words(&content), 4)?;
    if let Some(query) = text::fts_any(&words) {
        let mut stmt = conn.prepare_cached(
            "SELECT m.id, m.content FROM memories_fts f JOIN memories m ON m.id = f.rowid
             WHERE memories_fts MATCH ?1 AND m.id != ?2 AND m.scope = ?3 AND m.status = 'active'
             AND m.kind != 'temporary' ORDER BY f.rank LIMIT ?4",
        )?;
        let rows = stmt.query_map(params![query, id, scope, CANDIDATES], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (other, other_content) = row?;
            if compare(&content, &other_content) == Relation::Conflict
                && !found.iter().any(|(i, _)| *i == other)
            {
                found.push((other, ConflictReason::PossibleContradiction));
            }
        }
    }
    let mut created = Vec::new();
    for (other, reason) in found {
        let (a, b) = if id < other { (id, other) } else { (other, id) };
        let inserted = conn.execute(
            "INSERT OR IGNORE INTO memory_conflicts (first_id, second_id, reason, detected_at)
             VALUES (?1, ?2, ?3, ?4)",
            params![a, b, reason.as_str(), now],
        )?;
        if inserted > 0 {
            let cid = conn.last_insert_rowid();
            let other_uid: String =
                conn.query_row("SELECT uid FROM memories WHERE id = ?1", [other], |r| {
                    r.get(0)
                })?;
            created.push(Conflict {
                id: cid,
                first: uid.clone(),
                second: other_uid,
                reason,
                detected_at: now,
            });
        }
    }
    Ok(created)
}

impl MemoryEngine {
    /// Open (unresolved) conflicts between active memories.
    pub fn conflicts(&self) -> Result<Vec<Conflict>> {
        let conn = self.lock_mem();
        let mut stmt = conn.prepare(
            "SELECT c.id, a.uid, b.uid, c.reason, c.detected_at FROM memory_conflicts c
             JOIN memories a ON a.id = c.first_id JOIN memories b ON b.id = c.second_id
             WHERE c.resolved = 0 AND a.status = 'active' AND b.status = 'active'
             ORDER BY c.detected_at DESC, c.id DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Conflict {
                id: r.get(0)?,
                first: r.get(1)?,
                second: r.get(2)?,
                reason: ConflictReason::parse(&r.get::<_, String>(3)?),
                detected_at: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    /// Looks for conflicts among all active memories of the persistent tier
    /// (for example after an import). Returns the number of new conflicts.
    pub fn scan_conflicts(&self) -> Result<usize> {
        self.writable()?;
        let now = self.now();
        let mut conn = self.lock_mem();
        let ids: Vec<i64> = {
            let mut stmt = conn.prepare("SELECT id FROM memories WHERE status = 'active'")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let mut total = 0;
        for chunk in ids.chunks(500) {
            let tx = conn.transaction()?;
            for id in chunk {
                total += detect(&tx, *id, now)?.len();
            }
            tx.commit()?;
        }
        Ok(total)
    }

    /// Settles a conflict. `KeepFirst`/`KeepSecond` mark the other memory as
    /// superseded: it stays visible to the user but is never recalled.
    pub fn resolve_conflict(&self, conflict_id: i64, resolution: Resolution) -> Result<()> {
        self.writable()?;
        let now = self.now();
        let mut conn = self.lock_mem();
        let tx = conn.transaction()?;
        let (first, second): (i64, i64) = tx
            .query_row(
                "SELECT first_id, second_id FROM memory_conflicts WHERE id = ?1 AND resolved = 0",
                [conflict_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(|| MemoryError::NotFound(format!("conflict {conflict_id}")))?;
        let (keep, drop) = match resolution {
            Resolution::KeepBoth => (None, None),
            Resolution::KeepFirst => (Some(first), Some(second)),
            Resolution::KeepSecond => (Some(second), Some(first)),
        };
        if let (Some(keep), Some(drop)) = (keep, drop) {
            let keep_uid: String =
                tx.query_row("SELECT uid FROM memories WHERE id = ?1", [keep], |r| {
                    r.get(0)
                })?;
            let drop_uid: String =
                tx.query_row("SELECT uid FROM memories WHERE id = ?1", [drop], |r| {
                    r.get(0)
                })?;
            tx.execute(
                "UPDATE memories SET status = 'superseded', superseded_by = ?2, updated_at = ?3
                 WHERE id = ?1",
                params![drop, keep_uid, now],
            )?;
            tx.execute(
                "UPDATE memory_conflicts SET resolved = 1 WHERE first_id = ?1 OR second_id = ?1",
                [drop],
            )?;
            record_event(
                &tx,
                now,
                "superseded",
                Some(&drop_uid),
                None,
                Some(&keep_uid),
            )?;
        }
        tx.execute(
            "UPDATE memory_conflicts SET resolved = 1 WHERE id = ?1",
            [conflict_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Makes a superseded memory active again.
    pub fn reactivate(&self, uid: &str) -> Result<Memory> {
        self.writable()?;
        let now = self.now();
        let mut conn = self.lock_mem();
        let tx = conn.transaction()?;
        let (id, m) = load_by_uid(&tx, uid)?.ok_or_else(|| MemoryError::NotFound(uid.into()))?;
        if m.status == Status::Active {
            return Ok(m);
        }
        tx.execute(
            "UPDATE memories SET status = 'active', superseded_by = NULL, updated_at = ?2 WHERE id = ?1",
            params![id, now],
        )?;
        record_event(&tx, now, "reactivated", Some(uid), Some(m.kind), None)?;
        let (_, out) = load_by_uid(&tx, uid)?.ok_or_else(|| MemoryError::NotFound(uid.into()))?;
        tx.commit()?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_identical_wording_is_a_duplicate() {
        assert!(matches!(
            compare(
                "I prefer the dark theme in every editor",
                "I prefer the dark theme in every editor!"
            ),
            Relation::Duplicate(_)
        ));
        assert!(matches!(
            compare("Meeting with Anna at 10", "Anna meeting at 10"),
            Relation::Duplicate(_)
        ));
    }

    #[test]
    fn a_negation_or_number_turns_it_into_a_conflict() {
        assert_eq!(
            compare("I like tea", "I do not like tea"),
            Relation::Conflict
        );
        assert_eq!(
            compare("I don't like tea", "I like tea"),
            Relation::Conflict
        );
        assert_eq!(
            compare("Meeting with Anna at 10", "Meeting with Anna at 11"),
            Relation::Conflict
        );
        assert_eq!(
            compare("Ich mag Tee", "Ich mag keinen Tee"),
            Relation::Conflict
        );
    }

    #[test]
    fn different_topics_are_unrelated() {
        assert_eq!(
            compare("My editor is Neovim", "The cat sleeps on the sofa"),
            Relation::Unrelated
        );
    }
}
