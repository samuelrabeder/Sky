//! Turns the tool calls of one streamed reply into [`ToolCall`]s (ADR 0010).
//!
//! The protocols differ in how calls arrive: Ollama and Gemini send each
//! call complete, the OpenAI-compatible protocol and Anthropic send the
//! arguments as text fragments keyed by an index. [`ToolCalls`] covers both
//! and applies the same rules to every provider:
//!
//! - at most [`MAX_TOOL_CALLS_PER_MESSAGE`] calls per reply and at most
//!   [`MAX_TOOL_ARGUMENTS_BYTES`] of argument text per call; more is an
//!   `invalidResponse` error, so a runaway reply cannot exhaust memory;
//! - at most [`MAX_REPLY_TOOL_ARGUMENTS_BYTES`] of argument text across all
//!   calls of one reply, counting calls still arriving and finished ones, so
//!   64 calls of 1 MiB each cannot add up to 64 MiB and every reply still
//!   fits the text budget of the request that sends it back;
//! - a call needs a name that [`validate_tool_name`] accepts;
//! - ids are unique within the reply: the server's id when it sent a usable
//!   one, otherwise `call_<n>`;
//! - arguments that are not a JSON object of acceptable depth are kept as
//!   the raw text in a JSON string (see [`ToolCall::arguments`]).

use serde_json::Value;

use crate::http::invalid_response;
use crate::types::{
    check_tool_call_id, json_depth_at_most, json_len, shorten, validate_tool_name,
    MAX_CONTENT_BYTES, MAX_JSON_DEPTH, MAX_TOOL_ARGUMENTS_BYTES, MAX_TOOL_CALLS_PER_MESSAGE,
};

/// Most argument bytes all tool calls of one reply may carry together:
/// pending argument text plus the serialized arguments of finished calls.
/// Tied to the request text budget [`MAX_CONTENT_BYTES`], because the calls
/// are sent back to the model in the next request.
pub(crate) const MAX_REPLY_TOOL_ARGUMENTS_BYTES: usize = MAX_CONTENT_BYTES;
use crate::{ProviderError, ToolCall};

/// Parses streamed argument text. Empty text means "no arguments" (`{}`);
/// a JSON object within [`MAX_JSON_DEPTH`] is returned as such; anything
/// else is returned verbatim as a JSON string.
pub(crate) fn parse_arguments(text: &str) -> Value {
    if text.trim().is_empty() {
        return Value::Object(serde_json::Map::new());
    }
    match serde_json::from_str::<Value>(text) {
        Ok(v) if v.is_object() && json_depth_at_most(&v, MAX_JSON_DEPTH) => v,
        _ => Value::String(text.to_owned()),
    }
}

/// Arguments a server sent as a JSON value (Ollama, Gemini). An object is
/// kept; a string is parsed like streamed text; any other value, or an
/// object nested too deeply, is kept as its serialized text.
fn normalize_arguments(value: Value) -> Value {
    match value {
        Value::Object(_) if json_depth_at_most(&value, MAX_JSON_DEPTH) => value,
        Value::Null => Value::Object(serde_json::Map::new()),
        Value::String(text) => parse_arguments(&text),
        // Arrays, numbers, booleans and over-deep objects. Depth was
        // bounded by the parser (serde_json stops at 128 levels).
        other => Value::String(other.to_string()),
    }
}

/// A call whose arguments are still arriving.
struct Pending {
    key: u64,
    id: Option<String>,
    name: String,
    arguments: String,
}

/// Tool-call bookkeeping for one streamed reply.
pub(crate) struct ToolCalls {
    provider: String,
    /// Ids handed out so far in this reply.
    ids: Vec<String>,
    pending: Vec<Pending>,
    /// Argument text held by `pending`.
    pending_bytes: usize,
    /// Serialized argument bytes of the calls finished so far.
    finished_bytes: usize,
}

impl ToolCalls {
    pub(crate) fn new(provider: &str) -> Self {
        Self {
            provider: provider.to_owned(),
            ids: Vec::new(),
            pending: Vec::new(),
            pending_bytes: 0,
            finished_bytes: 0,
        }
    }

    fn total_cap_error(&self) -> ProviderError {
        self.error(format!(
            "the arguments of all tool calls in the reply exceed {} MiB",
            MAX_REPLY_TOOL_ARGUMENTS_BYTES / (1024 * 1024)
        ))
    }

    fn error(&self, message: String) -> ProviderError {
        invalid_response(&self.provider, message)
    }

    fn check_count(&self) -> Result<(), ProviderError> {
        if self.ids.len() + self.pending.len() >= MAX_TOOL_CALLS_PER_MESSAGE {
            return Err(self.error(format!(
                "the reply has more than {MAX_TOOL_CALLS_PER_MESSAGE} tool calls"
            )));
        }
        Ok(())
    }

    /// The server's id if it is usable and new in this reply, otherwise the
    /// first free `call_<n>`.
    fn assign_id(&mut self, offered: Option<String>) -> String {
        let id = match offered {
            Some(id) if check_tool_call_id(&id).is_ok() && !self.ids.contains(&id) => id,
            _ => {
                let mut n = self.ids.len() + 1;
                loop {
                    let candidate = format!("call_{n}");
                    if !self.ids.contains(&candidate) {
                        break candidate;
                    }
                    n += 1;
                }
            }
        };
        self.ids.push(id.clone());
        id
    }

    fn build(
        &mut self,
        id: Option<String>,
        name: String,
        arguments: Value,
        signature: Option<String>,
    ) -> Result<ToolCall, ProviderError> {
        if validate_tool_name(&name).is_err() {
            return Err(self.error(format!(
                "the model called a tool with the invalid name {:?}",
                shorten(&name)
            )));
        }
        let bytes = json_len(&arguments);
        if bytes > MAX_TOOL_ARGUMENTS_BYTES {
            return Err(self.error(format!(
                "the arguments of tool {:?} exceed {} MiB",
                name,
                MAX_TOOL_ARGUMENTS_BYTES / (1024 * 1024)
            )));
        }
        let finished = self.finished_bytes.saturating_add(bytes);
        if finished.saturating_add(self.pending_bytes) > MAX_REPLY_TOOL_ARGUMENTS_BYTES {
            return Err(self.total_cap_error());
        }
        self.finished_bytes = finished;
        Ok(ToolCall {
            id: self.assign_id(id.filter(|i| !i.is_empty())),
            name,
            arguments,
            signature: signature.filter(|s| !s.is_empty()),
        })
    }

    /// A call that arrived complete.
    pub(crate) fn complete(
        &mut self,
        id: Option<String>,
        name: String,
        arguments: Value,
        signature: Option<String>,
    ) -> Result<ToolCall, ProviderError> {
        self.check_count()?;
        self.build(id, name, normalize_arguments(arguments), signature)
    }

    /// Whether call `key` has started and not finished yet.
    pub(crate) fn is_open(&self, key: u64) -> bool {
        self.pending.iter().any(|p| p.key == key)
    }

    /// The highest key of a call that is still open.
    pub(crate) fn last_open_key(&self) -> Option<u64> {
        self.pending.iter().map(|p| p.key).max()
    }

    /// The id the server gave call `key`, if any.
    pub(crate) fn open_id(&self, key: u64) -> Option<&str> {
        self.pending
            .iter()
            .find(|p| p.key == key)
            .and_then(|p| p.id.as_deref())
    }

    /// Starts call `key`, or adds the id and name a later fragment carries.
    /// A name arrives once; a repeated, identical name is ignored and a
    /// different one is taken as a continuation (some servers split it).
    pub(crate) fn begin(
        &mut self,
        key: u64,
        id: Option<String>,
        name: Option<String>,
    ) -> Result<(), ProviderError> {
        let id = id.filter(|i| !i.is_empty());
        let name = name.unwrap_or_default();
        if let Some(p) = self.pending.iter_mut().find(|p| p.key == key) {
            if p.id.is_none() {
                p.id = id;
            }
            if !name.is_empty() && p.name != name {
                p.name.push_str(&name);
            }
            if p.name.len() > crate::types::MAX_TOOL_NAME_LEN {
                let name = shorten(&p.name);
                return Err(self.error(format!(
                    "the model called a tool with the invalid name {name:?}"
                )));
            }
            return Ok(());
        }
        self.check_count()?;
        self.pending.push(Pending {
            key,
            id,
            name,
            arguments: String::new(),
        });
        Ok(())
    }

    /// Appends argument text to call `key`, starting it if needed.
    pub(crate) fn append(&mut self, key: u64, fragment: &str) -> Result<(), ProviderError> {
        if !self.is_open(key) {
            self.begin(key, None, None)?;
        }
        let limit = MAX_TOOL_ARGUMENTS_BYTES;
        let total = self
            .pending_bytes
            .saturating_add(self.finished_bytes)
            .saturating_add(fragment.len());
        if total > MAX_REPLY_TOOL_ARGUMENTS_BYTES {
            return Err(self.total_cap_error());
        }
        let Some(p) = self.pending.iter_mut().find(|p| p.key == key) else {
            return Ok(());
        };
        if p.arguments.len() + fragment.len() > limit {
            return Err(self.error(format!(
                "the arguments of a tool call exceed {} MiB",
                limit / (1024 * 1024)
            )));
        }
        p.arguments.push_str(fragment);
        self.pending_bytes += fragment.len();
        Ok(())
    }

    /// Finishes call `key`. `None` when no such call is open.
    pub(crate) fn finish(&mut self, key: u64) -> Result<Option<ToolCall>, ProviderError> {
        let Some(i) = self.pending.iter().position(|p| p.key == key) else {
            return Ok(None);
        };
        let p = self.pending.remove(i);
        self.pending_bytes -= p.arguments.len();
        let arguments = parse_arguments(&p.arguments);
        self.build(p.id, p.name, arguments, None).map(Some)
    }

    /// Finishes every open call, in key order.
    pub(crate) fn finish_all(&mut self) -> Result<Vec<ToolCall>, ProviderError> {
        let mut keys: Vec<u64> = self.pending.iter().map(|p| p.key).collect();
        keys.sort_unstable();
        let mut out = Vec::with_capacity(keys.len());
        for key in keys {
            if let Some(call) = self.finish(key)? {
                out.push(call);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn arguments_parse_to_objects_or_stay_verbatim() {
        assert_eq!(parse_arguments(""), json!({}));
        assert_eq!(parse_arguments("  "), json!({}));
        assert_eq!(parse_arguments(r#"{"a":1}"#), json!({"a":1}));
        assert_eq!(parse_arguments(r#"{"a":"#), json!(r#"{"a":"#));
        assert_eq!(parse_arguments("[1,2]"), json!("[1,2]"));
        assert_eq!(parse_arguments("42"), json!("42"));
        let deep = format!(
            "{}{}",
            r#"{"a":"#.repeat(70),
            "1".to_owned() + &"}".repeat(70)
        );
        assert!(parse_arguments(&deep).is_string());
    }

    #[test]
    fn complete_calls_get_unique_ids_and_normalized_arguments() {
        let mut c = ToolCalls::new("P");
        let a = c
            .complete(Some("x".into()), "f".into(), json!({"q":1}), None)
            .unwrap();
        assert_eq!(a.id, "x");
        // Duplicate, empty, missing and unusable ids are replaced.
        let b = c
            .complete(Some("x".into()), "f".into(), json!(null), None)
            .unwrap();
        assert_eq!(b.id, "call_2");
        assert_eq!(b.arguments, json!({}));
        let d = c
            .complete(
                Some("has space".into()),
                "f".into(),
                json!("{\"k\":true}"),
                None,
            )
            .unwrap();
        assert_eq!(d.id, "call_3");
        assert_eq!(d.arguments, json!({"k":true}));
        let e = c
            .complete(None, "f".into(), json!([1]), Some(String::new()))
            .unwrap();
        assert_eq!(e.arguments, json!("[1]"));
        assert_eq!(e.signature, None);
    }

    #[test]
    fn generated_ids_skip_ids_the_server_used() {
        let mut c = ToolCalls::new("P");
        c.complete(Some("call_2".into()), "f".into(), json!({}), None)
            .unwrap();
        let next = c.complete(None, "f".into(), json!({}), None).unwrap();
        assert_eq!(next.id, "call_3");
    }

    #[test]
    fn invalid_names_are_invalid_responses() {
        let mut c = ToolCalls::new("P");
        for name in ["", "has space", &"x".repeat(65)] {
            let err = c.complete(None, name.into(), json!({}), None).unwrap_err();
            assert_eq!(err.code(), "invalidResponse", "{name}");
        }
    }

    #[test]
    fn streamed_fragments_assemble_in_key_order() {
        let mut c = ToolCalls::new("P");
        c.begin(1, Some("b".into()), Some("second".into())).unwrap();
        c.begin(0, Some("a".into()), Some("first".into())).unwrap();
        c.append(0, r#"{"x":"#).unwrap();
        c.append(1, "{}").unwrap();
        c.append(0, "1}").unwrap();
        // A repeated name is ignored, a different fragment is appended.
        c.begin(0, None, Some("first".into())).unwrap();
        let calls = c.finish_all().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            (calls[0].id.as_str(), calls[0].name.as_str()),
            ("a", "first")
        );
        assert_eq!(calls[0].arguments, json!({"x":1}));
        assert_eq!(calls[1].arguments, json!({}));
        assert!(c.finish_all().unwrap().is_empty());
        assert_eq!(c.finish(7).unwrap(), None);
    }

    #[test]
    fn caps_hold_for_count_and_argument_size() {
        let mut c = ToolCalls::new("P");
        for i in 0..MAX_TOOL_CALLS_PER_MESSAGE {
            c.complete(None, "f".into(), json!({}), None)
                .unwrap_or_else(|e| panic!("{i}: {e}"));
        }
        assert_eq!(
            c.complete(None, "f".into(), json!({}), None)
                .unwrap_err()
                .code(),
            "invalidResponse"
        );
        assert_eq!(
            c.begin(0, None, Some("f".into())).unwrap_err().code(),
            "invalidResponse"
        );

        let mut c = ToolCalls::new("P");
        c.begin(0, None, Some("f".into())).unwrap();
        let chunk = "x".repeat(64 * 1024);
        let mut err = None;
        for _ in 0..(MAX_TOOL_ARGUMENTS_BYTES / chunk.len() + 1) {
            if let Err(e) = c.append(0, &chunk) {
                err = Some(e);
                break;
            }
        }
        assert_eq!(err.expect("cap reached").code(), "invalidResponse");
    }

    #[test]
    fn argument_bytes_of_one_reply_are_capped_in_total() {
        let chunk = "x".repeat(MAX_TOOL_ARGUMENTS_BYTES - 16);
        let calls_to_cap = MAX_REPLY_TOOL_ARGUMENTS_BYTES / chunk.len();
        assert!(calls_to_cap < MAX_TOOL_CALLS_PER_MESSAGE);

        // Streamed calls: pending and finished text both count.
        let mut c = ToolCalls::new("P");
        let mut err = None;
        for key in 0..MAX_TOOL_CALLS_PER_MESSAGE as u64 {
            c.begin(key, None, Some("f".into())).unwrap();
            if let Err(e) = c.append(key, &chunk) {
                err = Some((key, e));
                break;
            }
            if key % 2 == 0 {
                // Alternate between finished and still-open calls.
                c.finish(key).unwrap();
            }
        }
        let (key, e) = err.expect("the reply cap was reached");
        assert_eq!(key as usize, calls_to_cap);
        assert_eq!(e.code(), "invalidResponse");
        assert!(e.to_string().contains("all tool calls"), "{e}");

        // Complete calls (Ollama, Gemini) count as well.
        let mut c = ToolCalls::new("P");
        let big = json!({ "s": "y".repeat(MAX_TOOL_ARGUMENTS_BYTES - 16) });
        let mut refused = None;
        for i in 0..MAX_TOOL_CALLS_PER_MESSAGE {
            if let Err(e) = c.complete(None, "f".into(), big.clone(), None) {
                refused = Some((i, e));
                break;
            }
        }
        let (i, e) = refused.expect("the reply cap was reached");
        assert_eq!(i, calls_to_cap);
        assert_eq!(e.code(), "invalidResponse");
    }

    #[test]
    fn split_names_are_joined_and_capped() {
        let mut c = ToolCalls::new("P");
        c.begin(0, None, Some("get_".into())).unwrap();
        c.begin(0, None, Some("time".into())).unwrap();
        assert_eq!(c.finish(0).unwrap().unwrap().name, "get_time");
        c.begin(1, None, Some("a".repeat(40))).unwrap();
        assert!(c.begin(1, None, Some("b".repeat(40))).is_err());
    }
}
