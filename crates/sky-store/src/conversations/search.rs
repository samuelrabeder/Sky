//! Full-text search over conversation titles and message text (FTS5).
//!
//! The user's text never reaches FTS5 as query syntax: it is split at
//! whitespace and every piece becomes a quoted phrase (embedded quotes
//! doubled) with a prefix star, so `AND`, `NEAR`, `-`, `*`, `:`, `^`,
//! parentheses and quotes are all searched for as text. Pieces are combined
//! with the implicit AND. Pieces without a letter or digit are dropped,
//! because the tokenizer would turn them into an empty phrase.

use rusqlite::{params, Connection};

use super::{
    invalid, ConversationError, Result, SearchHit, MAX_SEARCH_LIMIT, MAX_SEARCH_QUERY_CHARS,
};

/// Tokens of context around a match in a message snippet.
const SNIPPET_TOKENS: i64 = 12;

/// The FTS5 query for `query`, or `None` if nothing searchable is left.
/// NUL and other control characters separate pieces like a space (a NUL
/// would otherwise end the query text inside SQLite).
pub(super) fn fts_query(query: &str) -> Option<String> {
    let spaced: String = query
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let phrases: Vec<String> = spaced
        .split_whitespace()
        .filter(|piece| piece.chars().any(char::is_alphanumeric))
        .map(|piece| format!("\"{}\"*", piece.replace('"', "\"\"")))
        .collect();
    if phrases.is_empty() {
        None
    } else {
        Some(phrases.join(" "))
    }
}

/// Title matches first (most recently changed conversation first), then
/// message matches by relevance; at most `limit` hits in all. An empty or
/// punctuation-only query finds nothing.
pub(super) fn search(conn: &Connection, query: &str, limit: usize) -> Result<Vec<SearchHit>> {
    if !(1..=MAX_SEARCH_LIMIT).contains(&limit) {
        return invalid(format!("limit must be 1-{MAX_SEARCH_LIMIT}"));
    }
    if query.chars().count() > MAX_SEARCH_QUERY_CHARS {
        return invalid(format!(
            "the search text is longer than {MAX_SEARCH_QUERY_CHARS} characters"
        ));
    }
    let Some(fts) = fts_query(query) else {
        return Ok(Vec::new());
    };
    let max = i64::try_from(limit).unwrap_or(i64::MAX);

    let mut hits = Vec::with_capacity(limit);
    let mut stmt = conn.prepare(
        "SELECT c.id, c.title, c.updated_at,
                highlight(conversation_titles_fts, 1, char(1), char(2))
         FROM conversation_titles_fts t
         JOIN conversations c ON c.id = t.conversation_id
         WHERE conversation_titles_fts MATCH ?1
         ORDER BY c.updated_at DESC, c.id
         LIMIT ?2",
    )?;
    let titles = stmt.query_map(params![fts, max], |r| {
        Ok(SearchHit {
            conversation_id: r.get(0)?,
            title: r.get(1)?,
            updated_at: r.get(2)?,
            message_id: None,
            snippet: r.get(3)?,
        })
    })?;
    for hit in titles {
        hits.push(hit.map_err(ConversationError::from)?);
    }

    let rest = max - i64::try_from(hits.len()).unwrap_or(max);
    if rest > 0 {
        let mut stmt = conn.prepare(
            "SELECT c.id, c.title, c.updated_at, m.id,
                    snippet(messages_fts, 0, char(1), char(2), '…', ?3)
             FROM messages_fts f
             JOIN messages m ON m.seq = f.rowid
             JOIN conversations c ON c.id = m.conversation_id
             WHERE messages_fts MATCH ?1
             ORDER BY f.rank, m.created_at DESC
             LIMIT ?2",
        )?;
        let messages = stmt.query_map(params![fts, rest, SNIPPET_TOKENS], |r| {
            Ok(SearchHit {
                conversation_id: r.get(0)?,
                title: r.get(1)?,
                updated_at: r.get(2)?,
                message_id: Some(r.get(3)?),
                snippet: r.get(4)?,
            })
        })?;
        for hit in messages {
            hits.push(hit.map_err(ConversationError::from)?);
        }
    }
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::fts_query;

    #[test]
    fn every_piece_is_a_quoted_prefix_phrase() {
        assert_eq!(fts_query("hello"), Some("\"hello\"*".into()));
        assert_eq!(
            fts_query("  rust   tauri "),
            Some("\"rust\"* \"tauri\"*".into())
        );
        assert_eq!(
            fts_query("say \"hi\" NEAR(x)"),
            Some("\"say\"* \"\"\"hi\"\"\"* \"NEAR(x)\"*".into())
        );
        assert_eq!(
            fts_query("AND OR NOT"),
            Some("\"AND\"* \"OR\"* \"NOT\"*".into())
        );
    }

    #[test]
    fn pieces_without_letters_or_digits_are_dropped() {
        assert_eq!(fts_query(""), None);
        assert_eq!(fts_query("   "), None);
        assert_eq!(fts_query("* - ( ) \" ^ : +"), None);
        assert_eq!(fts_query("- x"), Some("\"x\"*".into()));
    }

    #[test]
    fn nul_and_control_characters_are_spaces() {
        assert_eq!(
            fts_query("hello\0world"),
            Some("\"hello\"* \"world\"*".into())
        );
        assert_eq!(fts_query("a\u{1}b\u{7f}"), Some("\"a\"* \"b\"*".into()));
        assert_eq!(fts_query("\0\0"), None);
    }
}
