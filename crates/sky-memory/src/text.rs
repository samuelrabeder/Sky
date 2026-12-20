//! Small text helpers shared by search, duplicate detection and summaries.

use std::collections::HashSet;

use sha2::{Digest, Sha256};

/// English and German function words; they carry no topic information.
const STOPWORDS: &[&str] = &[
    "a", "an", "the", "and", "or", "but", "if", "of", "to", "in", "on", "at", "by", "for", "with",
    "is", "are", "was", "were", "be", "been", "am", "it", "its", "this", "that", "these", "those",
    "i", "you", "he", "she", "we", "they", "my", "your", "his", "her", "our", "their", "me", "us",
    "as", "from", "so", "do", "does", "did", "has", "have", "had", "will", "would", "can", "could",
    "should", "not", "no", "der", "die", "das", "den", "dem", "des", "ein", "eine", "einen",
    "einem", "einer", "und", "oder", "aber", "ist", "sind", "war", "waren", "bin", "ich", "du",
    "er", "sie", "es", "wir", "ihr", "mein", "meine", "meinen", "dein", "von", "zu", "im", "in",
    "am", "an", "auf", "mit", "für", "nicht", "kein", "keine", "den", "als", "auch", "wie", "bei",
    "nach", "zum", "zur", "dass", "wird", "wurde", "hat", "haben",
];

pub(crate) fn is_stopword(token: &str) -> bool {
    STOPWORDS.contains(&token)
}

/// Lower-cases and replaces every run of non-alphanumeric characters with one
/// space.
pub(crate) fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.extend(c.to_lowercase());
        } else {
            pending_space = true;
        }
    }
    out
}

pub(crate) fn tokens(text: &str) -> Vec<String> {
    normalize(text)
        .split(' ')
        .filter(|t| !t.is_empty())
        .map(str::to_string)
        .collect()
}

/// Topic words: tokens without stop words, deduplicated, order preserved.
pub(crate) fn content_words(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    tokens(text)
        .into_iter()
        .filter(|t| !is_stopword(t) && seen.insert(t.clone()))
        .collect()
}

/// SHA-256 of the normalized text, hex encoded. Two texts that differ only
/// in case, spacing or punctuation hash alike.
pub(crate) fn content_hash(text: &str) -> String {
    hex(&Sha256::digest(normalize(text).as_bytes()))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        s.push(DIGITS[(b >> 4) as usize] as char);
        s.push(DIGITS[(b & 15) as usize] as char);
    }
    s
}

pub(crate) fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f32 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count() as f32;
    inter / ((a.len() + b.len()) as f32 - inter)
}

/// Builds an FTS5 `MATCH` expression from free text. Every term is quoted, so
/// no user input can act as FTS syntax. Terms are OR-ed (bm25 ranks texts that
/// match more terms higher); the last term also matches as a prefix so that
/// results appear while typing.
pub(crate) fn fts_query(text: &str) -> Option<String> {
    let mut words = content_words(text);
    if words.is_empty() {
        words = tokens(text);
    }
    words.truncate(32);
    let last = words.len().checked_sub(1)?;
    let terms: Vec<String> = words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            if i == last {
                format!("\"{w}\"*")
            } else {
                format!("\"{w}\"")
            }
        })
        .collect();
    Some(terms.join(" OR "))
}

/// FTS expression that matches texts sharing any of the given words, for
/// candidate lookup (duplicates, conflicts).
pub(crate) fn fts_any(words: &[String]) -> Option<String> {
    let terms: Vec<String> = words.iter().take(24).map(|w| format!("\"{w}\"")).collect();
    if terms.is_empty() {
        None
    } else {
        Some(terms.join(" OR "))
    }
}

/// Rough token count for budgeting prompts. Deliberately pessimistic
/// (3 characters per token) so a budget is never exceeded by the estimate's
/// error.
pub(crate) fn estimate_tokens(text: &str) -> usize {
    text.chars().count().div_ceil(3)
}

/// Truncates at a character boundary.
pub(crate) fn truncate_chars(text: &str, max: usize) -> &str {
    match text.char_indices().nth(max) {
        Some((i, _)) => &text[..i],
        None => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_ignores_case_spacing_and_punctuation() {
        assert_eq!(normalize("  Hello,   WORLD!! "), "hello world");
        assert_eq!(content_hash("Hello, World"), content_hash("hello   world!"));
        assert_ne!(content_hash("hello world"), content_hash("hello worlds"));
        assert_eq!(normalize("Käse—Ärger"), "käse ärger");
    }

    #[test]
    fn jaccard_is_symmetric_and_bounded() {
        let a: HashSet<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        let b: HashSet<String> = ["b", "c", "d"].iter().map(|s| s.to_string()).collect();
        assert!((jaccard(&a, &b) - 0.5).abs() < 1e-6);
        assert_eq!(jaccard(&a, &b), jaccard(&b, &a));
        assert!((jaccard(&a, &a) - 1.0).abs() < 1e-6);
        assert_eq!(jaccard(&a, &HashSet::new()), 0.0);
    }

    #[test]
    fn fts_query_quotes_everything() {
        let q = fts_query("the \"quoted\" AND NEAR(x) -- editor*").unwrap();
        assert!(!q.contains('('));
        assert!(!q.contains("--"));
        assert!(q.ends_with("\"editor\"*"));
        assert!(fts_query("!!! ???").is_none());
        // Only stop words: fall back to the raw tokens.
        assert_eq!(fts_query("the of").unwrap(), "\"the\" OR \"of\"*");
    }

    #[test]
    fn truncation_respects_char_boundaries() {
        assert_eq!(truncate_chars("äöüß", 2), "äö");
        assert_eq!(truncate_chars("ab", 5), "ab");
    }
}
