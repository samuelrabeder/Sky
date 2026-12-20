//! Prompt prefix stability and cache breakpoint planning.
//!
//! Local servers (llama.cpp based) reuse the KV cache of the longest common
//! token prefix between two requests; hosted APIs with explicit prompt caching
//! bill a cached prefix at a fraction of the price. Both reward the same
//! discipline: keep the beginning of the prompt byte-identical between
//! requests and put volatile content last.
//!
//! This module measures how much of a request could be reused, flags content
//! that silently breaks the prefix, and plans cache breakpoints.

use serde_json::Value;
use sky_providers::ChatMessage;

use crate::tokens::estimate_tokens;

/// How much of `next` repeats the start of `prev`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PrefixMatch {
    /// Leading messages that are identical (role and content).
    pub whole_messages: usize,
    /// Characters shared by the first differing pair of messages (same role).
    pub partial_chars: usize,
    /// Estimated tokens covered by the shared prefix.
    pub reusable_tokens: u32,
    /// Estimated tokens of `next`.
    pub total_tokens: u32,
}

impl PrefixMatch {
    pub fn reuse_ratio(&self) -> f32 {
        if self.total_tokens == 0 {
            0.0
        } else {
            self.reusable_tokens as f32 / self.total_tokens as f32
        }
    }
}

/// Compares two consecutive requests of one conversation.
pub fn common_prefix(prev: &[ChatMessage], next: &[ChatMessage]) -> PrefixMatch {
    let mut whole = 0;
    let mut reusable = 0u32;
    for (a, b) in prev.iter().zip(next) {
        if a == b {
            whole += 1;
            reusable += estimate_tokens(&b.content) + 4;
        } else {
            break;
        }
    }
    let mut partial = 0;
    if let (Some(a), Some(b)) = (prev.get(whole), next.get(whole)) {
        if a.role == b.role {
            let shared: String = a
                .content
                .chars()
                .zip(b.content.chars())
                .take_while(|(x, y)| x == y)
                .map(|(x, _)| x)
                .collect();
            partial = shared.chars().count();
            reusable += estimate_tokens(&shared);
        }
    }
    PrefixMatch {
        whole_messages: whole,
        partial_chars: partial,
        reusable_tokens: reusable,
        total_tokens: next.iter().map(|m| estimate_tokens(&m.content) + 4).sum(),
    }
}

/// Something in a stable prompt part that changes between requests.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Volatile {
    pub kind: &'static str,
    /// Byte offset in the inspected text.
    pub offset: usize,
}

/// Finds dates, clock times and UUID-like ids in `text`. Put such values at
/// the end of the prompt (or drop them): in a system prompt they change the
/// prefix on every request and cancel caching.
pub fn find_volatile(text: &str) -> Vec<Volatile> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let digit = |i: usize| b.get(i).is_some_and(u8::is_ascii_digit);
    let hex = |i: usize| b.get(i).is_some_and(u8::is_ascii_hexdigit);
    let mut i = 0;
    while i < b.len() {
        // YYYY-MM-DD
        if digit(i)
            && digit(i + 1)
            && digit(i + 2)
            && digit(i + 3)
            && b.get(i + 4) == Some(&b'-')
            && digit(i + 5)
            && digit(i + 6)
            && b.get(i + 7) == Some(&b'-')
            && digit(i + 8)
            && digit(i + 9)
        {
            out.push(Volatile {
                kind: "date",
                offset: i,
            });
            i += 10;
            continue;
        }
        // HH:MM
        if digit(i)
            && digit(i + 1)
            && b.get(i + 2) == Some(&b':')
            && digit(i + 3)
            && digit(i + 4)
            && (i == 0 || !digit(i - 1))
        {
            out.push(Volatile {
                kind: "time",
                offset: i,
            });
            i += 5;
            continue;
        }
        // 8-4-4-4-12 hex id
        if (0..8).all(|k| hex(i + k))
            && b.get(i + 8) == Some(&b'-')
            && (9..13).all(|k| hex(i + k))
            && b.get(i + 13) == Some(&b'-')
            && (14..18).all(|k| hex(i + k))
            && b.get(i + 18) == Some(&b'-')
            && (19..23).all(|k| hex(i + k))
            && b.get(i + 23) == Some(&b'-')
            && (24..36).all(|k| hex(i + k))
        {
            out.push(Volatile {
                kind: "uuid",
                offset: i,
            });
            i += 36;
            continue;
        }
        i += 1;
    }
    out
}

/// Sorts tool definitions by name so the serialised list is identical between
/// requests. `serde_json` writes object keys in sorted order unless its
/// `preserve_order` feature is on, so sorting the array is enough.
pub fn canonical_tool_order(tools: &mut [Value]) {
    tools.sort_by(|a, b| tool_name(a).cmp(tool_name(b)));
}

fn tool_name(v: &Value) -> &str {
    v.get("name")
        .or_else(|| v.pointer("/function/name"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

/// One block of a request, in prompt order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    pub name: &'static str,
    pub tokens: u32,
    /// `true` if the content is identical across the requests of a session
    /// (tool list, system prompt) or only ever appended to (history).
    pub stable: bool,
}

/// Chooses where to place cache breakpoints.
///
/// A breakpoint caches everything before it, so it belongs at the end of the
/// last stable block of each kind. Rules: a breakpoint is only useful when the
/// prefix up to it has at least `min_tokens` (providers refuse to cache short
/// prefixes); at most `max_breakpoints` are used; the segments after the first
/// volatile one never get a breakpoint because their prefix changes.
///
/// Returns indices into `segments` after which a breakpoint should be set.
pub fn plan_breakpoints(
    segments: &[Segment],
    min_tokens: u32,
    max_breakpoints: usize,
) -> Vec<usize> {
    let mut candidates = Vec::new();
    let mut running = 0u32;
    for (i, s) in segments.iter().enumerate() {
        if !s.stable {
            break;
        }
        running += s.tokens;
        if running >= min_tokens {
            candidates.push(i);
        }
    }
    // Keep the latest breakpoints: the last one captures the longest prefix,
    // earlier ones act as fall-backs when a later block changes.
    let skip = candidates.len().saturating_sub(max_breakpoints);
    candidates.split_off(skip)
}

/// Relative cost of a request with a cached prefix, as a fraction of the
/// uncached cost. `read_factor` and `write_factor` are the provider's price
/// multipliers for cache reads and writes; pass current published values.
pub fn relative_cost(
    prefix_tokens: u32,
    rest_tokens: u32,
    hit: bool,
    read_factor: f32,
    write_factor: f32,
) -> f32 {
    let total = (prefix_tokens + rest_tokens).max(1) as f32;
    let factor = if hit { read_factor } else { write_factor };
    (prefix_tokens as f32 * factor + rest_tokens as f32) / total
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use sky_providers::Role;

    fn m(role: Role, s: &str) -> ChatMessage {
        ChatMessage::new(role, s)
    }

    #[test]
    fn appending_a_turn_reuses_everything_before() {
        let a = vec![
            m(Role::System, "sys"),
            m(Role::User, "hi"),
            m(Role::Assistant, "hello"),
        ];
        let mut b = a.clone();
        b.push(m(Role::User, "next question"));
        let p = common_prefix(&a, &b);
        assert_eq!(p.whole_messages, 3);
        assert!(p.reuse_ratio() > 0.5);
    }

    #[test]
    fn editing_the_system_prompt_kills_reuse() {
        let a = vec![m(Role::System, "Today is Monday"), m(Role::User, "hi")];
        let b = vec![m(Role::System, "Today is Tuesday"), m(Role::User, "hi")];
        let p = common_prefix(&a, &b);
        assert_eq!(p.whole_messages, 0);
        assert_eq!(p.partial_chars, "Today is ".len());
        assert!(p.reuse_ratio() < 0.5);
    }

    #[test]
    fn empty_input_has_zero_ratio() {
        assert_eq!(common_prefix(&[], &[]).reuse_ratio(), 0.0);
    }

    #[test]
    fn volatile_values_are_found() {
        let v = find_volatile("Now: 2026-12-19 18:53, id 123e4567-e89b-12d3-a456-426614174000.");
        let kinds: Vec<_> = v.iter().map(|x| x.kind).collect();
        assert_eq!(kinds, ["date", "time", "uuid"]);
        assert!(find_volatile("You are a helpful assistant.").is_empty());
        assert!(find_volatile("version 1.2.3 build 12345").is_empty());
    }

    #[test]
    fn tools_are_sorted_by_name() {
        let mut t = vec![
            json!({"name": "zeta"}),
            json!({"function": {"name": "alpha"}}),
            json!({"name": "mid"}),
        ];
        canonical_tool_order(&mut t);
        let names: Vec<_> = t.iter().map(|v| tool_name(v).to_owned()).collect();
        assert_eq!(names, ["alpha", "mid", "zeta"]);
    }

    fn seg(name: &'static str, tokens: u32, stable: bool) -> Segment {
        Segment {
            name,
            tokens,
            stable,
        }
    }

    #[test]
    fn breakpoints_follow_stable_blocks_and_minimum() {
        let s = [
            seg("tools", 600, true),
            seg("system", 700, true),
            seg("memory", 300, true),
            seg("history", 2000, true),
            seg("now", 50, false),
            seg("user", 100, false),
        ];
        assert_eq!(plan_breakpoints(&s, 1024, 4), [1, 2, 3]);
        assert_eq!(plan_breakpoints(&s, 1024, 2), [2, 3]);
        assert!(plan_breakpoints(&s, 10_000, 4).is_empty());
    }

    #[test]
    fn volatile_segment_blocks_later_breakpoints() {
        let s = [
            seg("system", 1500, true),
            seg("clock", 20, false),
            seg("history", 5000, true),
        ];
        assert_eq!(plan_breakpoints(&s, 1024, 4), [0]);
    }

    #[test]
    fn cost_model() {
        let hit = relative_cost(9000, 1000, true, 0.1, 1.25);
        let miss = relative_cost(9000, 1000, false, 0.1, 1.25);
        assert!((hit - 0.19).abs() < 1e-3);
        assert!(miss > 1.0);
    }
}
