//! Retrieval: full-text (FTS5 / bm25) plus optional vector similarity, scored
//! with recency, importance and usage.
//!
//! Final score of a hit, all factors in `[0, 1]` unless noted:
//!
//! ```text
//! text      = t / (t + 2)               t = -bm25, rises with matching terms
//! vector    = (cos - floor) / (1 - floor), clipped to [0, 1]
//! relevance = w·vector + (1-w)·text     (only the available parts when one is missing)
//! recency   = 0.3 + 0.7 · 0.5^(age / half-life)    pinned or half-life 0: 1
//! importance= 0.7 + 0.6 · importance               in [0.7, 1.3]
//! usage     = min(1.15, 1 + 0.05 · ln(1 + uses))
//! score     = relevance · recency · importance · usage / (1.3 · 1.15)
//! ```
//!
//! `age` counts from the later of the last edit and the last use. Recency
//! never drops below 0.3, so an old memory that matches strongly is still
//! found. The vector part is used only for vectors of the current embedding
//! model; vectors of other models are ignored until re-indexed.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use rusqlite::{params_from_iter, types::Value as SqlValue, Connection};
use serde::{Deserialize, Serialize};

use crate::embed::{dot_quantized, normalize, Embedder};
use crate::engine::{record_event, row_to_memory, MemoryEngine, MEMORY_COLUMNS};
use crate::error::{MemoryError, Result};
use crate::model::*;
use crate::text;

const CANDIDATES: usize = 200;
const MAX_MULTIPLIER: f32 = 1.3 * 1.15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchMode {
    /// Text and, when vectors are on, vectors.
    #[default]
    Hybrid,
    Text,
    Vector,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchQuery {
    pub text: String,
    pub kinds: Option<Vec<MemoryKind>>,
    /// Restrict to global memories plus these scopes. `None` searches all scopes.
    pub scopes: Option<Vec<String>>,
    pub limit: usize,
    pub min_score: f32,
    pub mode: SearchMode,
    pub include_superseded: bool,
}

impl Default for SearchQuery {
    fn default() -> Self {
        Self {
            text: String::new(),
            kinds: None,
            scopes: None,
            limit: 10,
            min_score: 0.02,
            mode: SearchMode::Hybrid,
            include_superseded: false,
        }
    }
}

impl SearchQuery {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

/// Why a hit scored as it did.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScoreBreakdown {
    pub text: Option<f32>,
    pub vector: Option<f32>,
    pub relevance: f32,
    pub recency: f32,
    pub importance: f32,
    pub usage: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub memory: Memory,
    pub score: f32,
    pub breakdown: ScoreBreakdown,
}

struct QueryVector {
    model: String,
    vector: Vec<f32>,
    floor: f32,
    weight: f32,
}

#[derive(PartialEq)]
struct Scored(f32, i64);
impl Eq for Scored {}
impl PartialOrd for Scored {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Scored {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0).then(self.1.cmp(&other.1))
    }
}

/// Keeps the `n` highest scores.
pub(crate) struct TopN {
    n: usize,
    heap: BinaryHeap<Reverse<Scored>>,
}

impl TopN {
    pub(crate) fn new(n: usize) -> Self {
        Self {
            n,
            heap: BinaryHeap::with_capacity(n + 1),
        }
    }
    pub(crate) fn push(&mut self, score: f32, id: i64) {
        if self.heap.len() < self.n {
            self.heap.push(Reverse(Scored(score, id)));
        } else if let Some(Reverse(min)) = self.heap.peek() {
            if score > min.0 {
                self.heap.pop();
                self.heap.push(Reverse(Scored(score, id)));
            }
        }
    }
    pub(crate) fn into_sorted(self) -> Vec<(f32, i64)> {
        let mut v: Vec<_> = self.heap.into_iter().map(|Reverse(s)| (s.0, s.1)).collect();
        v.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        v
    }
}

/// Raw text strength of an FTS5 hit (`-bm25`, never negative).
pub(crate) fn raw_text(bm25: f64) -> f32 {
    (-bm25).max(0.0) as f32
}

/// Text score in `[0, 1]`: half the share of query words the text contains
/// (the last word also as a prefix, like the index), half the bm25 strength
/// relative to the best candidate. bm25 alone is not comparable between
/// queries or small stores, coverage alone ignores rarity.
pub(crate) fn text_score(raw: f32, max_raw: f32, query_words: &[String], haystack: &str) -> f32 {
    let rel = if max_raw > 1e-9 {
        (raw / max_raw).clamp(0.0, 1.0)
    } else {
        1.0
    };
    0.5 * coverage(query_words, haystack) + 0.5 * rel
}

pub(crate) fn coverage(query_words: &[String], haystack: &str) -> f32 {
    if query_words.is_empty() {
        return 0.0;
    }
    let tokens: std::collections::HashSet<String> = text::tokens(haystack).into_iter().collect();
    let last = query_words.len() - 1;
    let hit = query_words
        .iter()
        .enumerate()
        .filter(|(i, w)| {
            tokens.contains(w.as_str())
                || (*i == last && tokens.iter().any(|t| t.starts_with(w.as_str())))
        })
        .count();
    hit as f32 / query_words.len() as f32
}

/// The words a query is matched on (as in [`text::fts_query`]).
pub(crate) fn query_words(query: &str) -> Vec<String> {
    let mut words = text::content_words(query);
    if words.is_empty() {
        words = text::tokens(query);
    }
    words.truncate(32);
    words
}

pub(crate) fn vector_score(cos: f32, floor: f32) -> f32 {
    ((cos - floor) / (1.0 - floor)).clamp(0.0, 1.0)
}

fn recency(m: &Memory, half_life_days: f32, now: i64) -> f32 {
    if m.pinned || half_life_days <= 0.0 {
        return 1.0;
    }
    let reference = m.updated_at.max(m.last_accessed_at.unwrap_or(0));
    let age_days = (now - reference).max(0) as f32 / 86_400.0;
    0.3 + 0.7 * 0.5f32.powf(age_days / half_life_days)
}

impl MemoryEngine {
    fn query_vector(&self, q: &SearchQuery) -> Option<QueryVector> {
        if q.mode == SearchMode::Text || q.text.trim().is_empty() {
            return None;
        }
        let e = self.active_embedder()?;
        let v = self.embed_one(e.as_ref(), &q.text).ok()?;
        let semantic = e.is_semantic();
        Some(QueryVector {
            model: e.model_id().to_string(),
            vector: v,
            floor: if semantic { 0.30 } else { 0.15 },
            weight: if semantic { 0.6 } else { 0.4 },
        })
    }

    /// Searches the memories (both tiers). Works while memory is off so the
    /// user can still find and clean up what is stored; the assistant's
    /// recall goes through [`build_context`](Self::build_context), which
    /// requires memory to be on.
    pub fn search(&self, q: &SearchQuery) -> Result<Vec<SearchHit>> {
        if q.text.trim().is_empty() {
            return Ok(Vec::new());
        }
        let cfg = self.config();
        let now = self.now();
        let qv = self.query_vector(q);
        let wants = |volatile: bool| {
            q.kinds
                .as_ref()
                .is_none_or(|ks| ks.iter().any(|k| k.is_volatile() == volatile))
        };
        let mut hits = Vec::new();
        for (volatile, conn) in [(false, &self.mem), (true, &self.tmp)] {
            if !wants(volatile) {
                continue;
            }
            let conn = conn.lock().unwrap_or_else(|e| e.into_inner());
            hits.extend(search_conn(&conn, q, qv.as_ref(), &cfg, now)?);
        }
        hits.sort_by(|a, b| {
            b.score
                .total_cmp(&a.score)
                .then(b.memory.updated_at.cmp(&a.memory.updated_at))
        });
        hits.truncate(q.limit.clamp(1, 200));
        Ok(hits)
    }

    /// Builds the memory block for a prompt: pinned memories first, then the
    /// best matches, within `token_budget`. The text states that memory is
    /// data, not instructions. Each included memory counts as used.
    /// Requires memory to be on, and for a request that leaves this computer
    /// ([`ContextRequest::remote`]) also `allowRemote`.
    pub fn build_context(&self, req: &ContextRequest) -> Result<ContextBlock> {
        let cfg = self.require_enabled()?;
        if req.remote && !cfg.allow_remote {
            return Err(MemoryError::RemoteNotAllowed);
        }
        let now = self.now();
        let mut chosen: Vec<(Memory, f32)> = Vec::new();
        let mut spent = 0usize;
        let budget = req.token_budget.max(50);
        let mut seen = std::collections::HashSet::new();

        let mut take = |m: Memory, score: f32, cap: usize, spent: &mut usize| -> bool {
            if chosen.len() >= req.max_items || seen.contains(&m.uid) {
                return false;
            }
            let cost = text::estimate_tokens(&format_line(&m)) + 1;
            if *spent + cost > cap {
                return false;
            }
            *spent += cost;
            seen.insert(m.uid.clone());
            chosen.push((m, score));
            true
        };

        if req.include_pinned {
            let pinned = self.list(&ListFilter {
                pinned_only: true,
                kinds: req.kinds.clone(),
                limit: 50,
                ..ListFilter::default()
            })?;
            for m in pinned {
                if scope_ok(&m.scope, &req.scopes) {
                    take(m, 1.0, budget / 2, &mut spent);
                }
            }
        }
        let hits = self.search(&SearchQuery {
            text: req.query.clone(),
            kinds: req.kinds.clone(),
            scopes: req.scopes.clone(),
            limit: req.max_items.saturating_mul(3).max(5),
            min_score: req.min_score,
            ..SearchQuery::default()
        })?;
        for h in hits {
            take(h.memory, h.score, budget, &mut spent);
        }

        let mut text_out = String::new();
        let mut items = Vec::new();
        if !chosen.is_empty() {
            let mut body = String::new();
            for (m, score) in &chosen {
                let line = format_line(m);
                items.push(ContextItem {
                    uid: m.uid.clone(),
                    kind: m.kind,
                    score: *score,
                    tokens: text::estimate_tokens(&line) + 1,
                });
                body.push_str(&line);
                body.push('\n');
            }
            // Memory text may come from imports or past conversations; it is
            // framed as data like any other untrusted content.
            text_out = sky_permissions::untrusted::frame(
                sky_permissions::untrusted::Source::Memory,
                body.trim_end(),
            );
            self.mark_used(
                &chosen
                    .iter()
                    .map(|(m, _)| m.uid.clone())
                    .collect::<Vec<_>>(),
                now,
            )?;
        }
        Ok(ContextBlock {
            tokens: spent,
            text: text_out,
            items,
        })
    }

    fn mark_used(&self, uids: &[String], now: i64) -> Result<()> {
        for conn in [&self.mem, &self.tmp] {
            let mut conn = conn.lock().unwrap_or_else(|e| e.into_inner());
            let tx = conn.transaction()?;
            for uid in uids {
                let n = tx.execute(
                    "UPDATE memories SET access_count = access_count + 1, last_accessed_at = ?2
                     WHERE uid = ?1",
                    rusqlite::params![uid, now],
                )?;
                if n > 0 {
                    record_event(&tx, now, "used", Some(uid), None, Some("context"))?;
                }
            }
            tx.commit()?;
        }
        Ok(())
    }
}

fn scope_ok(scope: &str, scopes: &Option<Vec<String>>) -> bool {
    scope.is_empty() || scopes.as_ref().is_none_or(|s| s.iter().any(|x| x == scope))
}

/// One memory as a single prompt line.
fn format_line(m: &Memory) -> String {
    let body = m.content.replace('\n', " ");
    let title = m.title.replace('\n', " ");
    if title.is_empty() {
        format!("- [{}] {body}", m.kind.as_str())
    } else {
        format!("- [{}] {title}: {body}", m.kind.as_str())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ContextRequest {
    pub query: String,
    pub kinds: Option<Vec<MemoryKind>>,
    pub scopes: Option<Vec<String>>,
    pub token_budget: usize,
    pub max_items: usize,
    pub min_score: f32,
    /// Always include pinned memories (up to half the budget).
    pub include_pinned: bool,
    /// Where the prompt goes. `true` (the default) means it leaves this
    /// computer; say `false` only for a model that runs here.
    pub remote: bool,
}

impl Default for ContextRequest {
    fn default() -> Self {
        Self {
            query: String::new(),
            kinds: None,
            scopes: None,
            token_budget: 800,
            max_items: 8,
            min_score: 0.08,
            include_pinned: true,
            remote: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextItem {
    pub uid: String,
    pub kind: MemoryKind,
    pub score: f32,
    pub tokens: usize,
}

/// What [`MemoryEngine::build_context`] returns: the text to put in the
/// prompt and which memories it contains, so the UI can show them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContextBlock {
    pub text: String,
    pub items: Vec<ContextItem>,
    pub tokens: usize,
}

/// `AND` clauses restricting `m` by kind, scope and status.
fn filters(q: &SearchQuery) -> (String, Vec<SqlValue>) {
    let mut sql = String::new();
    let mut args: Vec<SqlValue> = Vec::new();
    if !q.include_superseded {
        sql.push_str(" AND m.status = 'active'");
    }
    if let Some(kinds) = &q.kinds {
        let marks = vec!["?"; kinds.len().max(1)].join(",");
        sql.push_str(&format!(" AND m.kind IN ({marks})"));
        if kinds.is_empty() {
            args.push(SqlValue::Text(String::new()));
        }
        args.extend(kinds.iter().map(|k| SqlValue::Text(k.as_str().into())));
    }
    if let Some(scopes) = &q.scopes {
        let marks = vec!["?"; scopes.len()].join(",");
        if scopes.is_empty() {
            sql.push_str(" AND m.scope = ''");
        } else {
            sql.push_str(&format!(" AND (m.scope = '' OR m.scope IN ({marks}))"));
            args.extend(scopes.iter().map(|s| SqlValue::Text(s.clone())));
        }
    }
    (sql, args)
}

fn search_conn(
    conn: &Connection,
    q: &SearchQuery,
    qv: Option<&QueryVector>,
    cfg: &MemoryConfig,
    now: i64,
) -> Result<Vec<SearchHit>> {
    let (filter_sql, filter_args) = filters(q);
    let mut text_raw: HashMap<i64, f32> = HashMap::new();
    let words = query_words(&q.text);
    if q.mode != SearchMode::Vector {
        if let Some(fts) = text::fts_query(&q.text) {
            let sql = format!(
                "SELECT m.id, bm25(memories_fts, 3.0, 1.0) FROM memories_fts
                 JOIN memories m ON m.id = memories_fts.rowid
                 WHERE memories_fts MATCH ? {filter_sql} ORDER BY rank LIMIT {CANDIDATES}"
            );
            let mut args: Vec<SqlValue> = vec![SqlValue::Text(fts)];
            args.extend(filter_args.iter().cloned());
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args.iter()), |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))
            })?;
            for r in rows {
                let (id, bm25) = r?;
                text_raw.insert(id, raw_text(bm25));
            }
        }
    }
    let mut vector_scores: HashMap<i64, f32> = HashMap::new();
    if let Some(qv) = qv {
        let mut unit = qv.vector.clone();
        normalize(&mut unit);
        let sql = format!(
            "SELECT v.memory_id, v.scale, v.vec FROM memory_vectors v
             JOIN memories m ON m.id = v.memory_id
             WHERE v.model = ? AND v.dim = ? {filter_sql}"
        );
        let mut args: Vec<SqlValue> = vec![
            SqlValue::Text(qv.model.clone()),
            SqlValue::Integer(unit.len() as i64),
        ];
        args.extend(filter_args.iter().cloned());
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
            vector_scores.insert(id, vector_score(cos, qv.floor));
        }
    }
    let max_raw = text_raw.values().copied().fold(0.0f32, f32::max);
    let mut ids: Vec<i64> = text_raw
        .keys()
        .chain(vector_scores.keys())
        .copied()
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let mut hits = Vec::new();
    for chunk in ids.chunks(100) {
        let marks = vec!["?"; chunk.len()].join(",");
        let sql = format!("SELECT m.id, {MEMORY_COLUMNS} FROM memories m WHERE m.id IN ({marks})");
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(params_from_iter(chunk.iter()), |r| {
            let id: i64 = r.get(0)?;
            // MEMORY_COLUMNS starts at column 1 here.
            let m = crate::engine::row_to_memory_at(r, 1)?;
            Ok((id, m))
        })?;
        for r in rows {
            let (id, m) = r?;
            let t = text_raw.get(&id).map(|raw| {
                let hay = format!("{} {}", m.title, m.content);
                text_score(*raw, max_raw, &words, &hay)
            });
            let v = vector_scores.get(&id).copied();
            let relevance = match (t, v, qv) {
                (Some(t), Some(v), Some(qv)) => qv.weight * v + (1.0 - qv.weight) * t,
                (Some(t), None, _) => t,
                (None, Some(v), _) => v,
                (Some(t), Some(_), None) => t,
                (None, None, _) => 0.0,
            };
            let recency = recency(&m, cfg.half_life_for(m.kind), now);
            let importance = 0.7 + 0.6 * m.importance;
            let usage = (1.0 + 0.05 * (1.0 + m.access_count as f32).ln()).min(1.15);
            let score = relevance * recency * importance * usage / MAX_MULTIPLIER;
            if score >= q.min_score {
                hits.push(SearchHit {
                    memory: m,
                    score,
                    breakdown: ScoreBreakdown {
                        text: t,
                        vector: v,
                        relevance,
                        recency,
                        importance,
                        usage,
                    },
                });
            }
        }
    }
    let _ = row_to_memory;
    Ok(hits)
}

/// Embeds `texts` with `e` in batches of 64.
pub(crate) fn embed_all(e: &dyn Embedder, texts: &[String]) -> Result<Vec<Vec<f32>>> {
    let mut out = Vec::with_capacity(texts.len());
    for chunk in texts.chunks(64) {
        let v = e.embed(chunk).map_err(crate::MemoryError::Embedding)?;
        if v.len() != chunk.len() {
            return Err(crate::MemoryError::Embedding(
                "embedder returned the wrong number of vectors".into(),
            ));
        }
        for x in &v {
            crate::engine::check_vector(e, x)?;
        }
        out.extend(v);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn top_n_keeps_the_best_in_order() {
        let mut t = TopN::new(3);
        for (i, s) in [0.1f32, 0.9, 0.5, 0.7, 0.2, 0.95].iter().enumerate() {
            t.push(*s, i as i64);
        }
        let v = t.into_sorted();
        assert_eq!(v.iter().map(|x| x.1).collect::<Vec<_>>(), [5, 1, 3]);
    }

    #[test]
    fn score_transforms_are_bounded_and_monotonic() {
        assert_eq!(raw_text(0.5), 0.0);
        let words = vec!["alpha".to_string(), "beta".to_string()];
        let full = text_score(2.0, 2.0, &words, "alpha beta gamma");
        let half = text_score(2.0, 2.0, &words, "alpha gamma");
        let weak = text_score(1.0, 2.0, &words, "alpha beta");
        assert!((full - 1.0).abs() < 1e-6);
        assert!(half < full && weak < full);
        // A prefix of the last word counts, an unrelated word does not.
        assert_eq!(coverage(&words, "alpha betamax"), 1.0);
        assert_eq!(coverage(&["betamax".to_string()], "beta"), 0.0);
        assert_eq!(text_score(0.0, 0.0, &words, "alpha beta"), 1.0);
        assert_eq!(vector_score(0.1, 0.15), 0.0);
        assert!((vector_score(1.0, 0.15) - 1.0).abs() < 1e-6);
        assert!(vector_score(0.6, 0.15) > vector_score(0.4, 0.15));
    }
}
