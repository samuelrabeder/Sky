//! Context summaries: shortening long conversations for the prompt and
//! storing conversation summaries as memories.
//!
//! [`ExtractiveSummarizer`] works offline: it picks the most informative
//! sentences (by word frequency) and keeps them in their original order. It
//! does not rewrite or understand text. Implement [`Summarizer`] with a model
//! call for abstractive summaries.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::engine::MemoryEngine;
use crate::error::{MemoryError, Result};
use crate::model::*;
use crate::text;

pub trait Summarizer: Send + Sync {
    fn name(&self) -> &str;
    /// A summary of `input` of at most `max_chars` characters.
    fn summarize(&self, input: &str, max_chars: usize) -> std::result::Result<String, String>;
}

#[derive(Debug, Clone, Copy, Default)]
pub struct ExtractiveSummarizer;

fn sentences(input: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = input.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        match c {
            '\n' => {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                cur.clear();
            }
            '.' | '!' | '?' => {
                cur.push(*c);
                // A sentence ends at punctuation followed by space or the end,
                // so "3.14" and "e.g." fragments with digits stay whole.
                let next = chars.get(i + 1);
                if next.is_none_or(|n| n.is_whitespace()) {
                    if !cur.trim().is_empty() {
                        out.push(cur.trim().to_string());
                    }
                    cur.clear();
                }
            }
            _ => cur.push(*c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

impl Summarizer for ExtractiveSummarizer {
    fn name(&self) -> &str {
        "extractive"
    }

    fn summarize(&self, input: &str, max_chars: usize) -> std::result::Result<String, String> {
        let sents: Vec<String> = sentences(input)
            .into_iter()
            .filter(|s| text::tokens(s).len() >= 3)
            .collect();
        if sents.is_empty() {
            return Ok(text::truncate_chars(input.trim(), max_chars).to_string());
        }
        let mut freq: HashMap<String, f32> = HashMap::new();
        for s in &sents {
            for w in text::content_words(s) {
                *freq.entry(w).or_default() += 1.0;
            }
        }
        let mut scored: Vec<(usize, f32)> = sents
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let words = text::content_words(s);
                let sum: f32 = words.iter().map(|w| freq[w]).sum();
                let norm = (words.len().max(1) as f32).sqrt();
                let position = if i == 0 { 1.25 } else { 1.0 };
                (i, sum / norm * position)
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        let mut picked: Vec<usize> = Vec::new();
        let mut used = 0usize;
        let best = scored.first().map_or(0.0, |s| s.1);
        for (i, score) in scored {
            // Skip filler: sentences far less informative than the best one.
            if score < best * 0.4 {
                break;
            }
            let len = sents[i].chars().count() + 1;
            if used + len > max_chars {
                continue;
            }
            used += len;
            picked.push(i);
        }
        if picked.is_empty() {
            // Even the best sentence is too long: cut it.
            let best = text::truncate_chars(&sents[0], max_chars);
            return Ok(best.to_string());
        }
        picked.sort_unstable();
        Ok(picked
            .into_iter()
            .map(|i| sents[i].as_str())
            .collect::<Vec<_>>()
            .join(" "))
    }
}

/// One message of a conversation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Turn {
    pub role: String,
    pub text: String,
}

/// Result of [`compress_context`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressedContext {
    /// Summary of the turns that were dropped, if any.
    pub summary: Option<String>,
    /// The most recent turns, unchanged and in order.
    pub recent: Vec<Turn>,
    /// Number of older turns replaced by the summary.
    pub summarized_turns: usize,
}

fn turn_tokens(t: &Turn) -> usize {
    text::estimate_tokens(&t.text) + 4
}

fn transcript(turns: &[Turn]) -> String {
    turns
        .iter()
        .map(|t| format!("{}: {}", t.role, t.text))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Fits a conversation into `token_budget`. The newest turns are kept
/// verbatim (at least `keep_recent`, as many as fit in 70 % of the budget);
/// older ones are replaced by a summary that fits the rest.
pub fn compress_context(
    turns: &[Turn],
    token_budget: usize,
    keep_recent: usize,
    summarizer: &dyn Summarizer,
) -> Result<CompressedContext> {
    let total: usize = turns.iter().map(turn_tokens).sum();
    if total <= token_budget {
        return Ok(CompressedContext {
            summary: None,
            recent: turns.to_vec(),
            summarized_turns: 0,
        });
    }
    let recent_budget = token_budget * 7 / 10;
    let mut keep = 0usize;
    let mut used = 0usize;
    for t in turns.iter().rev() {
        let cost = turn_tokens(t);
        if keep >= keep_recent && used + cost > recent_budget {
            break;
        }
        keep += 1;
        used += cost;
    }
    keep = keep.min(turns.len());
    let split = turns.len() - keep;
    if split == 0 {
        return Ok(CompressedContext {
            summary: None,
            recent: turns.to_vec(),
            summarized_turns: 0,
        });
    }
    let summary_chars = token_budget.saturating_sub(used).max(100) * 3;
    let summary = summarizer
        .summarize(&transcript(&turns[..split]), summary_chars)
        .map_err(MemoryError::Invalid)?;
    Ok(CompressedContext {
        summary: Some(summary),
        recent: turns[split..].to_vec(),
        summarized_turns: split,
    })
}

impl MemoryEngine {
    /// Stores (or refreshes) the summary memory of one conversation. There is
    /// at most one per conversation. Needs memory and automatic capture on;
    /// credentials found in the summary are replaced, never stored.
    pub fn summarize_conversation(
        &self,
        conversation_id: &str,
        turns: &[Turn],
        summarizer: &dyn Summarizer,
        max_chars: usize,
    ) -> Result<Memory> {
        let cfg = self.require_enabled()?;
        if !cfg.auto_capture {
            return Err(MemoryError::AutoCaptureOff);
        }
        if conversation_id.trim().is_empty() || turns.is_empty() {
            return Err(MemoryError::Invalid(
                "a conversation id and at least one turn are required".into(),
            ));
        }
        let max_chars = max_chars.clamp(200, MAX_CONTENT_CHARS);
        let input = text::truncate_chars(&transcript(turns), 200_000).to_string();
        let summary = summarizer
            .summarize(&input, max_chars)
            .map_err(MemoryError::Invalid)?;
        let existing = self.list(&ListFilter {
            kinds: Some(vec![MemoryKind::Conversation]),
            scope: Some(conversation_id.to_string()),
            origin: Some(Origin::Summary),
            limit: 1,
            ..ListFilter::default()
        })?;
        let mut new = NewMemory::new(MemoryKind::Conversation, summary.clone());
        new.title = "Conversation summary".into();
        new.scope = conversation_id.to_string();
        new.subject = Some("summary".into());
        new.origin = Origin::Summary;
        new.importance = Some(0.4);
        new.on_duplicate = DuplicatePolicy::Merge;
        match existing.first() {
            Some(old) => {
                let prepared = self.prepare(new, &cfg)?;
                self.update(
                    &old.uid,
                    MemoryPatch {
                        content: Some(prepared.content),
                        ..MemoryPatch::default()
                    },
                )
            }
            None => Ok(self.add(new)?.memory().clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(role: &str, text: &str) -> Turn {
        Turn {
            role: role.into(),
            text: text.into(),
        }
    }

    #[test]
    fn extractive_summary_keeps_informative_sentences_in_order() {
        let input = "The project uses Rust and Tauri for the desktop shell. \
                     Yesterday it rained. \
                     The Rust backend stores memories in SQLite. \
                     Lunch was fine. \
                     The Rust backend and the Tauri shell talk over IPC.";
        let s = ExtractiveSummarizer.summarize(input, 150).unwrap();
        assert!(s.chars().count() <= 150);
        assert!(s.contains("Rust"));
        assert!(!s.contains("Lunch"));
        let a = s.find("Tauri for").map(|i| i as i64).unwrap_or(-1);
        let b = s.find("IPC").map(|i| i as i64).unwrap_or(i64::MAX);
        assert!(a < b);
    }

    #[test]
    fn short_input_without_sentences_is_truncated() {
        let s = ExtractiveSummarizer.summarize("ok", 10).unwrap();
        assert_eq!(s, "ok");
        let s = ExtractiveSummarizer
            .summarize(&"word ".repeat(100), 20)
            .unwrap();
        assert!(s.chars().count() <= 20);
    }

    #[test]
    fn compression_keeps_recent_turns_and_summarises_the_rest() {
        let turns: Vec<Turn> = (0..40)
            .map(|i| turn("user", &format!("Message number {i} talks about topic {i} in some detail. It continues with more words here.")))
            .collect();
        let c = compress_context(&turns, 300, 4, &ExtractiveSummarizer).unwrap();
        assert!(c.summary.is_some());
        assert!(c.recent.len() >= 4);
        assert_eq!(c.recent.last(), turns.last());
        assert_eq!(c.summarized_turns + c.recent.len(), turns.len());
        let used: usize = c.recent.iter().map(turn_tokens).sum::<usize>()
            + text::estimate_tokens(c.summary.as_deref().unwrap());
        assert!(used <= 330, "{used} tokens");
    }

    #[test]
    fn nothing_is_dropped_when_it_fits() {
        let turns = vec![turn("user", "hello there friend")];
        let c = compress_context(&turns, 1000, 2, &ExtractiveSummarizer).unwrap();
        assert!(c.summary.is_none());
        assert_eq!(c.recent, turns);
    }
}
