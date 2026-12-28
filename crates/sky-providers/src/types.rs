use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ProviderError;

/// Longest accepted model identifier, in characters.
pub const MAX_MODEL_LEN: usize = 256;
/// Most messages a single request may carry.
pub const MAX_MESSAGES: usize = 1000;
/// Cap on the combined size of all message text, in bytes: message contents
/// plus the ids, names and serialized arguments of tool calls.
pub const MAX_CONTENT_BYTES: usize = 4 * 1024 * 1024;
/// Cap on the combined size of all message contents when at least one
/// message carries images or audio, in bytes (attachments are counted by
/// their base64 length). The text cap [`MAX_CONTENT_BYTES`] still applies to
/// text alone.
pub const MAX_REQUEST_BYTES_WITH_IMAGES: usize = 48 * 1024 * 1024;
/// Most images a single message may carry.
pub const MAX_IMAGES_PER_MESSAGE: usize = 4;
/// Largest accepted image, in decoded bytes.
pub const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;
/// Image MIME types the providers accept.
pub const ALLOWED_IMAGE_MIME_TYPES: [&str; 4] =
    ["image/png", "image/jpeg", "image/webp", "image/gif"];
/// Most audio clips a single message may carry.
pub const MAX_AUDIO_PER_MESSAGE: usize = 4;
/// Largest accepted audio clip, in decoded bytes.
pub const MAX_AUDIO_BYTES: usize = 10 * 1024 * 1024;
/// Audio MIME types Sky accepts. Which of them a provider can send is
/// checked by the provider before any network traffic.
pub const ALLOWED_AUDIO_MIME_TYPES: [&str; 4] =
    ["audio/wav", "audio/mpeg", "audio/ogg", "audio/flac"];
/// Most tool definitions a single request may carry.
pub const MAX_TOOLS: usize = 128;
/// Most tool calls a single assistant message (or streamed reply) may carry.
pub const MAX_TOOL_CALLS_PER_MESSAGE: usize = 64;
/// Longest tool or response-schema name, in characters (`[A-Za-z0-9_-]`).
pub const MAX_TOOL_NAME_LEN: usize = 64;
/// Longest tool call id, in characters (printable ASCII without spaces).
pub const MAX_TOOL_CALL_ID_LEN: usize = 256;
/// Longest tool description, in characters.
pub const MAX_TOOL_DESCRIPTION_CHARS: usize = 4096;
/// Largest serialized JSON schema of one tool or of the response format, in
/// bytes.
pub const MAX_SCHEMA_BYTES: usize = 64 * 1024;
/// Largest serialized size of all tool definitions plus the response schema
/// of one request, in bytes.
pub const MAX_TOOLS_BYTES: usize = 1024 * 1024;
/// Largest serialized arguments of one tool call, in bytes.
pub const MAX_TOOL_ARGUMENTS_BYTES: usize = 1024 * 1024;
/// Deepest nesting accepted in schemas and tool-call arguments (a scalar has
/// depth 1, `{"a": 1}` depth 2).
pub const MAX_JSON_DEPTH: usize = 64;
/// Inclusive upper bound for [`ChatRequest::temperature`].
pub const MAX_TEMPERATURE: f32 = 2.0;
/// Inclusive upper bound for [`ChatRequest::max_tokens`].
pub const MAX_OUTPUT_TOKENS: u32 = 1_000_000;

/// Who wrote a message. `Tool` messages carry the result of one tool call
/// (ADR 0010).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

/// An image attached to a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachment {
    /// One of [`ALLOWED_IMAGE_MIME_TYPES`].
    pub mime_type: String,
    /// The image bytes, standard base64 with padding and no data-URL prefix.
    pub data: String,
}

/// An audio clip attached to a user message (ADR 0010).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioAttachment {
    /// One of [`ALLOWED_AUDIO_MIME_TYPES`].
    pub mime_type: String,
    /// The audio bytes, standard base64 with padding and no data-URL prefix.
    pub data: String,
}

/// A tool call requested by the model (ADR 0010). It is data: nothing in
/// Sky executes it without validation (`sky-agent`) and a permission
/// decision.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    /// Pairs the call with its result ([`ChatMessage::tool_call_id`]). The
    /// server's id when it sent one, otherwise `call_<n>` numbered per reply.
    pub id: String,
    /// Name of a tool from [`ChatRequest::tools`].
    pub name: String,
    /// The arguments as the model produced them: a JSON object for a
    /// well-formed call. Argument text that is not a JSON object (invalid
    /// JSON, another JSON type, or nesting deeper than [`MAX_JSON_DEPTH`])
    /// is kept verbatim as a JSON string, so the caller can reject the call
    /// and still send the turn back with an error result. Only the
    /// OpenAI-compatible protocol can replay such a call; the others refuse
    /// it before sending.
    pub arguments: Value,
    /// Opaque token some servers attach to a call and require back
    /// unchanged with it (Gemini's thought signature). Never shown and never
    /// interpreted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

/// A tool the model may call (ADR 0010).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    /// 1 to 64 characters from `[A-Za-z0-9_-]`, unique within a request.
    pub name: String,
    /// What the tool does, for the model. Required (Gemini rejects tools
    /// without one).
    pub description: String,
    /// JSON schema of the arguments; its root must be `"type": "object"`.
    pub parameters: Value,
}

/// Constrains the format of the model's answer (ADR 0010).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ResponseFormat {
    /// Any valid JSON value. Not available on Anthropic, which only takes a
    /// schema.
    Json,
    /// JSON matching `schema`.
    #[serde(rename_all = "camelCase")]
    JsonSchema {
        /// 1 to 64 characters from `[A-Za-z0-9_-]`.
        name: String,
        schema: Value,
        /// Asks for exact schema adherence where the protocol has such a
        /// switch (OpenAI `strict`); ignored elsewhere.
        #[serde(default, skip_serializing_if = "is_false")]
        strict: bool,
    },
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// One message of a conversation. Additive fields (ADR 0010): every field
/// but `role` and `content` is optional on the wire and left out when empty,
/// so the plain `{role, content, images}` shape is unchanged.
///
/// Which fields a role may carry:
///
/// | role        | content | images | audio | toolCalls | toolCallId / toolError |
/// |-------------|---------|--------|-------|-----------|------------------------|
/// | `system`    | yes     | –      | –     | –         | –                      |
/// | `user`      | yes     | yes    | yes   | –         | –                      |
/// | `assistant` | yes     | –      | –     | yes       | –                      |
/// | `tool`      | yes     | –      | –     | –         | required / optional    |
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatMessage {
    pub role: Role,
    /// The text. For a `tool` message, the tool's result.
    pub content: String,
    /// Images sent with the message; empty (and omitted when serialized) for
    /// plain text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<ImageAttachment>,
    /// Audio clips sent with a user message.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub audio: Vec<AudioAttachment>,
    /// Tool calls the assistant made in this turn. Every call must be
    /// answered by a `tool` message before the next non-tool message.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// For `tool` messages: the [`ToolCall::id`] this result answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// For `tool` messages: the tool failed or was refused, and `content`
    /// says why. Sent as an error flag where the protocol has one
    /// (Anthropic `is_error`, Gemini `error`); elsewhere only the text
    /// tells.
    #[serde(default, skip_serializing_if = "is_false")]
    pub tool_error: bool,
    /// For assistant messages: the reasoning that came with this turn. Sent
    /// only to services that require it back (DeepSeek, with tools).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<String>,
}

impl ChatMessage {
    pub fn new(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            images: Vec::new(),
            audio: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            tool_error: false,
            reasoning: None,
        }
    }

    /// An assistant turn that calls tools, with optional accompanying text.
    pub fn assistant_tool_calls(content: impl Into<String>, calls: Vec<ToolCall>) -> Self {
        Self {
            tool_calls: calls,
            ..Self::new(Role::Assistant, content)
        }
    }

    /// The result of the tool call `call_id`.
    pub fn tool_result(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            tool_call_id: Some(call_id.into()),
            ..Self::new(Role::Tool, content)
        }
    }

    /// A failed or refused tool call `call_id`; `content` says why.
    pub fn tool_error(call_id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            tool_error: true,
            ..Self::tool_result(call_id, content)
        }
    }
}

/// Whether `value` nests no deeper than `max` levels. Iterative, so hostile
/// input cannot exhaust the stack; stops at the first level beyond `max`.
pub fn json_depth_at_most(value: &Value, max: usize) -> bool {
    let mut stack = vec![(value, 1usize)];
    while let Some((v, depth)) = stack.pop() {
        if depth > max {
            return false;
        }
        match v {
            Value::Array(items) => stack.extend(items.iter().map(|i| (i, depth + 1))),
            Value::Object(map) => stack.extend(map.values().map(|i| (i, depth + 1))),
            _ => {}
        }
    }
    true
}

/// Length of the compact JSON serialization of `value`, in bytes, without
/// building the string. Check the depth with [`json_depth_at_most`] first
/// for values that did not come from a parser.
pub fn json_len(value: &Value) -> usize {
    struct Counter(usize);
    impl std::io::Write for Counter {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 = self.0.saturating_add(buf.len());
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    // Serializing a `Value` into a writer that never fails cannot fail.
    match serde_json::to_writer(&mut counter, value) {
        Ok(()) => counter.0,
        Err(_) => usize::MAX,
    }
}

/// Checks a tool or response-schema name: 1 to 64 characters from
/// `[A-Za-z0-9_-]`, the set every implemented protocol accepts.
pub fn validate_tool_name(name: &str) -> Result<(), ProviderError> {
    let ok = !name.is_empty()
        && name.len() <= MAX_TOOL_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(ProviderError::InvalidRequest(format!(
            "tool name {:?} must be 1 to {MAX_TOOL_NAME_LEN} characters from A-Z, a-z, 0-9, _ and -",
            shorten(name)
        )))
    }
}

/// At most 64 characters of untrusted text, for error messages.
pub(crate) fn shorten(text: &str) -> String {
    const LIMIT: usize = 64;
    let mut out: String = text.chars().take(LIMIT).collect();
    if text.chars().nth(LIMIT).is_some() {
        out.push('…');
    }
    out
}

/// Base64 characters decoded per step by [`check_media_data`]; a multiple of
/// four, so every step but the last holds whole, unpadded groups.
const DECODE_CHUNK_CHARS: usize = 4096;

/// The limits of one kind of attachment.
struct MediaRules {
    /// "an image" or "an audio clip", used in error messages.
    noun: &'static str,
    allowed: &'static [&'static str],
    /// Error message for a type outside `allowed`.
    type_error: &'static str,
    max_bytes: usize,
}

const IMAGE_RULES: MediaRules = MediaRules {
    noun: "an image",
    allowed: &ALLOWED_IMAGE_MIME_TYPES,
    type_error: "images must be PNG, JPEG, WebP or GIF",
    max_bytes: MAX_IMAGE_BYTES,
};

const AUDIO_RULES: MediaRules = MediaRules {
    noun: "an audio clip",
    allowed: &ALLOWED_AUDIO_MIME_TYPES,
    type_error: "audio must be WAV, MP3, Ogg or FLAC",
    max_bytes: MAX_AUDIO_BYTES,
};

/// Checks what can be checked without decoding: type, alphabet length,
/// padding and the exact decoded size. Returns the decoded size.
fn check_media_shape(
    mime_type: &str,
    data: &str,
    rules: &MediaRules,
) -> Result<usize, ProviderError> {
    let invalid = |msg: String| Err(ProviderError::InvalidRequest(msg));
    let noun = rules.noun;
    if !rules.allowed.contains(&mime_type) {
        return invalid(rules.type_error.into());
    }
    let data = data.as_bytes();
    if data.is_empty() {
        return invalid(format!("{noun} is empty"));
    }
    // Canonical padded base64 always comes in groups of four characters.
    if !data.len().is_multiple_of(4) {
        return invalid(format!("{noun} is not valid base64"));
    }
    let padding = data.iter().rev().take_while(|b| **b == b'=').count();
    if padding > 2 {
        return invalid(format!("{noun} is not valid base64"));
    }
    let decoded = data.len() / 4 * 3 - padding;
    if decoded == 0 {
        return invalid(format!("{noun} is empty"));
    }
    if decoded > rules.max_bytes {
        return invalid(format!(
            "{noun} exceeds {} MiB",
            rules.max_bytes / (1024 * 1024)
        ));
    }
    Ok(decoded)
}

/// Whether `head` (the first decoded bytes) starts with the signature of
/// `mime_type`.
fn magic_matches(mime_type: &str, head: &[u8]) -> bool {
    match mime_type {
        "image/png" => head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]),
        "image/jpeg" => head.starts_with(&[0xFF, 0xD8, 0xFF]),
        "image/gif" => head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a"),
        "image/webp" => head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WEBP",
        "audio/wav" => head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WAVE",
        // An ID3v2 tag, or an MPEG audio frame header: 11 sync bits and a
        // layer other than "reserved" (which also tells it apart from AAC
        // ADTS, whose layer bits are zero).
        "audio/mpeg" => {
            head.starts_with(b"ID3")
                || (head.len() >= 2
                    && head[0] == 0xFF
                    && head[1] & 0xE0 == 0xE0
                    && head[1] & 0x06 != 0)
        }
        "audio/ogg" => head.starts_with(b"OggS"),
        "audio/flac" => head.starts_with(b"fLaC"),
        _ => false,
    }
}

/// Decodes the base64 of an attachment that passed [`check_media_shape`] in
/// fixed-size steps into `buf`, so no per-attachment allocation happens, and
/// compares the leading bytes with the declared type's signature.
fn check_media_data(
    mime_type: &str,
    data: &str,
    noun: &str,
    buf: &mut [u8; DECODE_CHUNK_CHARS / 4 * 3],
) -> Result<(), ProviderError> {
    let invalid = |msg: String| Err(ProviderError::InvalidRequest(msg));
    let data = data.as_bytes();
    let chunks = data.len().div_ceil(DECODE_CHUNK_CHARS);
    for (i, chunk) in data.chunks(DECODE_CHUNK_CHARS).enumerate() {
        // Padding may only end the whole string, never a middle step.
        if i + 1 < chunks && chunk.contains(&b'=') {
            return invalid(format!("{noun} is not valid base64"));
        }
        let Ok(n) = STANDARD.decode_slice(chunk, &mut buf[..]) else {
            return invalid(format!("{noun} is not valid base64"));
        };
        if i == 0 && !magic_matches(mime_type, &buf[..n]) {
            return invalid(format!(
                "{noun} does not look like its declared type {mime_type}"
            ));
        }
    }
    Ok(())
}

/// A tool call id: 1 to 256 printable ASCII characters without spaces.
pub(crate) fn check_tool_call_id(id: &str) -> Result<(), ProviderError> {
    let ok = !id.is_empty()
        && id.len() <= MAX_TOOL_CALL_ID_LEN
        && id.bytes().all(|b| b.is_ascii_graphic());
    if ok {
        Ok(())
    } else {
        Err(ProviderError::InvalidRequest(format!(
            "tool call id {:?} must be 1 to {MAX_TOOL_CALL_ID_LEN} printable ASCII characters without spaces",
            shorten(id)
        )))
    }
}

/// The arguments of `call` as the JSON object the Ollama, Anthropic and
/// Gemini protocols require. Arguments kept as unparsed text (see
/// [`ToolCall::arguments`]) cannot be sent there.
pub(crate) fn object_arguments<'a>(
    call: &'a ToolCall,
    provider: &str,
) -> Result<&'a serde_json::Map<String, Value>, ProviderError> {
    call.arguments.as_object().ok_or_else(|| {
        ProviderError::InvalidRequest(format!(
            "tool call {:?} has arguments that are not a JSON object, which {provider} cannot take; \
             start a new conversation or switch to the provider that produced it",
            shorten(&call.id)
        ))
    })
}

/// Checks one tool call of an assistant message and returns the bytes it
/// adds to the text budget.
fn check_tool_call(call: &ToolCall) -> Result<usize, ProviderError> {
    check_tool_call_id(&call.id)?;
    validate_tool_name(&call.name)?;
    if !call.arguments.is_object() && !call.arguments.is_string() {
        return Err(ProviderError::InvalidRequest(format!(
            "the arguments of tool call {:?} must be a JSON object (or the unparsed text as a string)",
            shorten(&call.id)
        )));
    }
    if !json_depth_at_most(&call.arguments, MAX_JSON_DEPTH) {
        return Err(ProviderError::InvalidRequest(format!(
            "the arguments of tool call {:?} nest deeper than {MAX_JSON_DEPTH} levels",
            shorten(&call.id)
        )));
    }
    let args = json_len(&call.arguments);
    if args > MAX_TOOL_ARGUMENTS_BYTES {
        return Err(ProviderError::InvalidRequest(format!(
            "the arguments of tool call {:?} exceed {} MiB",
            shorten(&call.id),
            MAX_TOOL_ARGUMENTS_BYTES / (1024 * 1024)
        )));
    }
    let signature = call.signature.as_ref().map_or(0, String::len);
    Ok(call.id.len() + call.name.len() + args + signature)
}

/// Checks which fields the message's role may carry, the per-message counts
/// and its tool calls. Returns the bytes the message adds to the text
/// budget.
fn check_message_shape(m: &ChatMessage) -> Result<usize, ProviderError> {
    let invalid = |msg: String| Err(ProviderError::InvalidRequest(msg));
    if m.images.len() > MAX_IMAGES_PER_MESSAGE {
        return invalid(format!(
            "more than {MAX_IMAGES_PER_MESSAGE} images in one message"
        ));
    }
    if !m.images.is_empty() && m.role != Role::User {
        return invalid("only user messages may carry images".into());
    }
    if m.audio.len() > MAX_AUDIO_PER_MESSAGE {
        return invalid(format!(
            "more than {MAX_AUDIO_PER_MESSAGE} audio clips in one message"
        ));
    }
    if !m.audio.is_empty() && m.role != Role::User {
        return invalid("only user messages may carry audio".into());
    }
    if !m.tool_calls.is_empty() && m.role != Role::Assistant {
        return invalid("only assistant messages may carry tool calls".into());
    }
    if m.tool_calls.len() > MAX_TOOL_CALLS_PER_MESSAGE {
        return invalid(format!(
            "more than {MAX_TOOL_CALLS_PER_MESSAGE} tool calls in one message"
        ));
    }
    match (&m.tool_call_id, m.role) {
        (None, Role::Tool) => return invalid("a tool message needs a tool call id".into()),
        (Some(id), Role::Tool) => check_tool_call_id(id)?,
        (Some(_), _) => return invalid("only tool messages may carry a tool call id".into()),
        (None, _) => {}
    }
    if m.tool_error && m.role != Role::Tool {
        return invalid("only tool messages may be marked as failed".into());
    }
    if m.reasoning.is_some() && m.role != Role::Assistant {
        return invalid("only assistant messages may carry reasoning".into());
    }
    let mut bytes = m.content.len()
        + m.tool_call_id.as_ref().map_or(0, String::len)
        + m.reasoning.as_ref().map_or(0, String::len);
    for (i, call) in m.tool_calls.iter().enumerate() {
        bytes = bytes.saturating_add(check_tool_call(call)?);
        if m.tool_calls[..i].iter().any(|c| c.id == call.id) {
            return invalid(format!(
                "tool call id {:?} appears twice in one message",
                shorten(&call.id)
            ));
        }
    }
    Ok(bytes)
}

/// Every tool call must be answered by exactly one `tool` message, and those
/// answers must follow their assistant message directly (in any order).
/// This is what every implemented protocol requires.
fn check_tool_pairing(messages: &[ChatMessage]) -> Result<(), ProviderError> {
    let unanswered = |id: &str| {
        Err(ProviderError::InvalidRequest(format!(
            "tool call {:?} has no result",
            shorten(id)
        )))
    };
    let mut open: Vec<&str> = Vec::new();
    for m in messages {
        if m.role == Role::Tool {
            let id = m.tool_call_id.as_deref().unwrap_or_default();
            match open.iter().position(|o| *o == id) {
                Some(i) => {
                    open.swap_remove(i);
                }
                None => {
                    return Err(ProviderError::InvalidRequest(format!(
                        "tool result {:?} answers no tool call of the preceding assistant message",
                        shorten(id)
                    )))
                }
            }
            continue;
        }
        if let Some(id) = open.first() {
            return unanswered(id);
        }
        if m.role == Role::Assistant {
            open = m.tool_calls.iter().map(|c| c.id.as_str()).collect();
        }
    }
    match open.first() {
        Some(id) => unanswered(id),
        None => Ok(()),
    }
}

/// Checks a JSON schema value (tool parameters or response schema) and
/// returns its serialized size.
fn check_schema(schema: &Value, what: &str) -> Result<usize, ProviderError> {
    let invalid = |msg: String| Err(ProviderError::InvalidRequest(msg));
    if !schema.is_object() {
        return invalid(format!("{what} must be a JSON object"));
    }
    if !json_depth_at_most(schema, MAX_JSON_DEPTH) {
        return invalid(format!("{what} nests deeper than {MAX_JSON_DEPTH} levels"));
    }
    let len = json_len(schema);
    if len > MAX_SCHEMA_BYTES {
        return invalid(format!("{what} exceeds {} KiB", MAX_SCHEMA_BYTES / 1024));
    }
    Ok(len)
}

fn check_tool_definition(tool: &ToolDefinition) -> Result<usize, ProviderError> {
    validate_tool_name(&tool.name)?;
    let what = format!("the parameters of tool {:?}", tool.name);
    if tool.description.trim().is_empty() {
        return Err(ProviderError::InvalidRequest(format!(
            "tool {:?} needs a description",
            tool.name
        )));
    }
    if tool.description.chars().count() > MAX_TOOL_DESCRIPTION_CHARS {
        return Err(ProviderError::InvalidRequest(format!(
            "the description of tool {:?} exceeds {MAX_TOOL_DESCRIPTION_CHARS} characters",
            tool.name
        )));
    }
    let len = check_schema(&tool.parameters, &what)?;
    if tool.parameters.get("type").and_then(Value::as_str) != Some("object") {
        return Err(ProviderError::InvalidRequest(format!(
            "{what} must be a schema with \"type\": \"object\""
        )));
    }
    Ok(len + tool.name.len() + tool.description.len())
}

/// See [`ChatRequest::output_limit`]. An upper bound for reasoning nobody
/// asked for, not an amount any service states.
const HIDDEN_REASONING_TOKENS: u32 = 2048;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatRequest {
    pub model: String,
    pub messages: Vec<ChatMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Upper bound for the number of generated tokens. Anthropic requires a
    /// value and falls back to 4096 when this is `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// Asks the server to return reasoning ("thinking") separately from the
    /// answer. The app sets it to `true` only when the model's
    /// `capabilities.reasoning` is `Some(true)`, and to `false` for titles
    /// and summaries; `None` leaves the server default. Ollama acts on both
    /// values, Anthropic, Gemini and the Responses API on `true`. Hosted
    /// services that count reasoning towards the output limit get a higher
    /// limit with `false` ([`ChatRequest::output_limit`]). The other
    /// OpenAI-compatible providers report whatever reasoning the server sends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub think: Option<bool>,
    /// Tools the model may call (ADR 0010). Calls come back as
    /// [`ChatEvent::ToolCall`]; nothing is executed by a provider.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolDefinition>,
    /// Constrains the answer to JSON (ADR 0010). `None` means free text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<ResponseFormat>,
    /// Server-side runtime options chosen by the app's resource manager
    /// (ADR 0021). Never taken from the WebView: the shell sets it after
    /// deserialising the request. Providers that cannot apply an option
    /// ignore it.
    #[serde(skip)]
    pub runtime: Option<RuntimeOptions>,
}

/// How long a local server keeps a model loaded after a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeepAlive {
    /// Unload right after the request.
    Unload,
    /// Unload after this many idle seconds.
    Seconds(u64),
    /// Keep loaded until unloaded explicitly.
    Forever,
}

/// Per-request options for local inference servers (ADR 0021).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RuntimeOptions {
    /// Context window per sequence (Ollama `num_ctx`).
    pub context: Option<u32>,
    /// Layers to offload to the GPU (Ollama `num_gpu`); `Some(0)` = CPU only.
    pub gpu_layers: Option<u32>,
    pub keep_alive: Option<KeepAlive>,
}

impl ChatRequest {
    /// [`ChatRequest::max_tokens`] for services whose limit also counts
    /// hidden reasoning. A model that reasons unasked would spend a short
    /// limit (a title gets 24 tokens) before its first word, and there is no
    /// "do not reason" that every model accepts. So a request that wants no
    /// reasoning gets room for it on top.
    pub(crate) fn output_limit(&self) -> Option<u32> {
        let room = match self.think {
            Some(false) => HIDDEN_REASONING_TOKENS,
            _ => 0,
        };
        self.max_tokens.map(|max| max.saturating_add(room))
    }

    /// Checks the request against provider-independent limits, including a
    /// full base64 decode of every image and audio clip and a check of its
    /// leading bytes against the declared type. The app shell calls this
    /// before a request goes to a provider.
    pub fn validate(&self) -> Result<(), ProviderError> {
        self.validate_structure()?;
        let mut buf = [0u8; DECODE_CHUNK_CHARS / 4 * 3];
        for m in &self.messages {
            for image in &m.images {
                check_media_data(&image.mime_type, &image.data, IMAGE_RULES.noun, &mut buf)?;
            }
            for clip in &m.audio {
                check_media_data(&clip.mime_type, &clip.data, AUDIO_RULES.noun, &mut buf)?;
            }
        }
        Ok(())
    }

    /// The checks of [`ChatRequest::validate`] that need no decoding: every
    /// limit, the role rules of [`ChatMessage`], tool-call pairing, tool
    /// definitions, the response format, attachment types, counts and
    /// (exact) decoded sizes, but not whether the base64 decodes or matches
    /// the declared type. Providers call this before any network traffic;
    /// it is linear in the request size and allocates only for tool-call
    /// bookkeeping. A request that only passed this check may still be
    /// rejected by the server.
    pub fn validate_structure(&self) -> Result<(), ProviderError> {
        let invalid = |msg: String| Err(ProviderError::InvalidRequest(msg));
        if self.model.trim().is_empty() {
            return invalid("no model selected".into());
        }
        if self.model.chars().count() > MAX_MODEL_LEN {
            return invalid(format!("model name exceeds {MAX_MODEL_LEN} characters"));
        }
        if self.messages.is_empty() {
            return invalid("at least one message is required".into());
        }
        if self.messages.len() > MAX_MESSAGES {
            return invalid(format!("more than {MAX_MESSAGES} messages"));
        }
        let content_limit = || {
            invalid(format!(
                "message content exceeds {} MiB",
                MAX_CONTENT_BYTES / (1024 * 1024)
            ))
        };
        // Plain text is summed first so an oversized request is refused
        // before any tool call is serialized for counting.
        let plain = self
            .messages
            .iter()
            .fold(0usize, |sum, m| sum.saturating_add(m.content.len()));
        if plain > MAX_CONTENT_BYTES {
            return content_limit();
        }
        let mut content_bytes = 0usize;
        for m in &self.messages {
            content_bytes = content_bytes.saturating_add(check_message_shape(m)?);
            if content_bytes > MAX_CONTENT_BYTES {
                return content_limit();
            }
        }
        check_tool_pairing(&self.messages)?;
        // Text plus base64 of all attachments so far; checked after every
        // attachment so an oversized request is refused before the rest is
        // looked at.
        let mut total = content_bytes;
        for m in &self.messages {
            let media = m
                .images
                .iter()
                .map(|i| (i.mime_type.as_str(), i.data.as_str(), &IMAGE_RULES))
                .chain(
                    m.audio
                        .iter()
                        .map(|a| (a.mime_type.as_str(), a.data.as_str(), &AUDIO_RULES)),
                );
            for (mime_type, data, rules) in media {
                total = total.saturating_add(data.len());
                if total > MAX_REQUEST_BYTES_WITH_IMAGES {
                    return invalid(format!(
                        "request exceeds {} MiB",
                        MAX_REQUEST_BYTES_WITH_IMAGES / (1024 * 1024)
                    ));
                }
                check_media_shape(mime_type, data, rules)?;
            }
        }
        self.check_tools()?;
        if let Some(t) = self.temperature {
            if !t.is_finite() || !(0.0..=MAX_TEMPERATURE).contains(&t) {
                return invalid(format!(
                    "temperature must be between 0 and {MAX_TEMPERATURE}"
                ));
            }
        }
        if let Some(n) = self.max_tokens {
            if !(1..=MAX_OUTPUT_TOKENS).contains(&n) {
                return invalid(format!(
                    "max tokens must be between 1 and {MAX_OUTPUT_TOKENS}"
                ));
            }
        }
        Ok(())
    }

    /// Tool definitions and the response format: names, descriptions,
    /// schemas, counts and the shared size budget.
    fn check_tools(&self) -> Result<(), ProviderError> {
        let invalid = |msg: String| Err(ProviderError::InvalidRequest(msg));
        if self.tools.len() > MAX_TOOLS {
            return invalid(format!("more than {MAX_TOOLS} tools"));
        }
        let mut bytes = 0usize;
        for (i, tool) in self.tools.iter().enumerate() {
            bytes = bytes.saturating_add(check_tool_definition(tool)?);
            if self.tools[..i].iter().any(|t| t.name == tool.name) {
                return invalid(format!("tool {:?} is defined twice", tool.name));
            }
        }
        if let Some(ResponseFormat::JsonSchema { name, schema, .. }) = &self.response_format {
            validate_tool_name(name).map_err(|_| {
                ProviderError::InvalidRequest(format!(
                    "response schema name {:?} must be 1 to {MAX_TOOL_NAME_LEN} characters from A-Z, a-z, 0-9, _ and -",
                    shorten(name)
                ))
            })?;
            bytes = bytes.saturating_add(check_schema(schema, "the response schema")?);
        }
        if bytes > MAX_TOOLS_BYTES {
            return invalid(format!(
                "tool definitions and response schema exceed {} MiB together",
                MAX_TOOLS_BYTES / (1024 * 1024)
            ));
        }
        Ok(())
    }

    /// Refuses audio before any traffic when the provider's protocol cannot
    /// carry it, or carries only some of the accepted types.
    pub(crate) fn check_audio_support(
        &self,
        provider: &str,
        supported: &[&str],
    ) -> Result<(), ProviderError> {
        let Some(clip) = self
            .messages
            .iter()
            .flat_map(|m| &m.audio)
            .find(|a| !supported.contains(&a.mime_type.as_str()))
        else {
            return Ok(());
        };
        Err(ProviderError::Unsupported(if supported.is_empty() {
            format!("{provider} does not accept audio input; transcribe the recording first")
        } else {
            format!(
                "{provider} does not accept {} audio; send WAV or MP3 instead",
                clip.mime_type
            )
        }))
    }
}

/// The name of the tool whose result is the `tool` message at `index`: the
/// matching call of the nearest preceding assistant message. Requests that
/// passed [`ChatRequest::validate_structure`] always have one.
pub(crate) fn tool_name_for(messages: &[ChatMessage], index: usize) -> Option<&str> {
    let id = messages.get(index)?.tool_call_id.as_deref()?;
    messages[..index]
        .iter()
        .rev()
        .find(|m| m.role == Role::Assistant)?
        .tool_calls
        .iter()
        .find(|c| c.id == id)
        .map(|c| c.name.as_str())
}

/// Where in the nearest preceding assistant message the call answered by
/// the `tool` message at `index` stands.
pub(crate) fn tool_call_position(messages: &[ChatMessage], index: usize) -> Option<usize> {
    let id = messages.get(index)?.tool_call_id.as_deref()?;
    messages[..index]
        .iter()
        .rev()
        .find(|m| m.role == Role::Assistant)?
        .tool_calls
        .iter()
        .position(|c| c.id == id)
}

/// The indices of `messages` in sending order: every run of adjacent `tool`
/// messages is put into the order of the calls they answer, because some
/// protocols match results to calls by position. Everything else keeps its
/// place.
pub(crate) fn call_order(messages: &[ChatMessage]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..messages.len()).collect();
    let mut start = 0;
    while start < messages.len() {
        if messages[start].role != Role::Tool {
            start += 1;
            continue;
        }
        let end = (start..messages.len())
            .find(|&i| messages[i].role != Role::Tool)
            .unwrap_or(messages.len());
        order[start..end].sort_by_key(|&i| tool_call_position(messages, i).unwrap_or(usize::MAX));
        start = end;
    }
    order
}

/// A message as the OpenAI-compatible and Ollama providers send it, after
/// [`merge_system_runs`]. System messages carry no attachments.
pub(crate) struct OutgoingMessage<'a> {
    pub role: Role,
    pub content: std::borrow::Cow<'a, str>,
    pub images: &'a [ImageAttachment],
    /// The (first) original message, for its other fields.
    pub source: &'a ChatMessage,
    /// The name of the answered tool, for `tool` messages.
    pub tool_name: Option<&'a str>,
}

/// Joins each run of adjacent system messages (including the leading ones)
/// into one, separated by a blank line. Some chat templates reject more than
/// one system message; other messages are borrowed unchanged. Tool results
/// come in the order of their calls ([`call_order`]).
pub(crate) fn merge_system_runs(messages: &[ChatMessage]) -> Vec<OutgoingMessage<'_>> {
    let mut out: Vec<OutgoingMessage<'_>> = Vec::with_capacity(messages.len());
    for i in call_order(messages) {
        let m = &messages[i];
        if m.role == Role::System {
            if let Some(last) = out.last_mut().filter(|l| l.role == Role::System) {
                let joined = last.content.to_mut();
                joined.push_str("\n\n");
                joined.push_str(&m.content);
                continue;
            }
        }
        out.push(OutgoingMessage {
            role: m.role,
            content: std::borrow::Cow::Borrowed(&m.content),
            images: &m.images,
            source: m,
            tool_name: (m.role == Role::Tool)
                .then(|| tool_name_for(messages, i))
                .flatten(),
        });
    }
    out
}

/// Incremental output of a chat completion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ChatEvent {
    /// A chunk of assistant text.
    #[serde(rename_all = "camelCase")]
    Delta { content: String },
    /// A chunk of reasoning ("thinking") text, exactly as the server sent it
    /// in its dedicated reasoning field. Never mixed into [`ChatEvent::Delta`].
    /// May appear before or between deltas.
    #[serde(rename_all = "camelCase")]
    Reasoning { content: String },
    /// Values removed from the request before it left the machine. Produced
    /// by the app shell, never by a provider; sent once, before any other
    /// event, and only when `count > 0`. `kinds` holds sorted, unique kind
    /// names.
    #[serde(rename_all = "camelCase")]
    Redacted { count: u32, kinds: Vec<String> },
    /// How many stored memories were added to the request. Produced by the
    /// app shell, never by a provider; sent once, before any provider event,
    /// and only when `count > 0`.
    #[serde(rename_all = "camelCase")]
    MemoryUsed { count: u32 },
    /// One complete tool call (ADR 0010), emitted once its arguments are
    /// fully received and before [`ChatEvent::Done`]. Servers only produce
    /// tool calls for requests that define [`ChatRequest::tools`]. The call
    /// is untrusted model output: it must be validated (`sky-agent`) and
    /// permitted before anything acts on it.
    ToolCall(ToolCall),
    /// The completion finished. Always the last event of a successful stream.
    #[serde(rename_all = "camelCase")]
    Done {
        finish_reason: Option<String>,
        usage: Option<Usage>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Usage {
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub total_duration_ms: Option<u64>,
    /// Time spent generating tokens, excluding prompt processing.
    pub eval_duration_ms: Option<u64>,
    /// Part of `prompt_tokens` that was read from the server's prompt cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u64>,
    /// Part of `completion_tokens` spent on reasoning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    /// What the server says the request cost, in millionths of its billing
    /// unit (OpenRouter: credits). Never calculated by Sky.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micros: Option<u64>,
}

/// What a model can do, as reported by its server. `None` means the server
/// did not say; values are never inferred from model names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCapabilities {
    /// Always `true` for the implemented providers.
    pub streaming: bool,
    /// Image input.
    pub vision: Option<bool>,
    pub audio_input: Option<bool>,
    /// Function or tool calls.
    pub tool_calling: Option<bool>,
    /// JSON-schema constrained output.
    pub structured_output: Option<bool>,
    /// Separate reasoning ("thinking") output.
    pub reasoning: Option<bool>,
    /// Input token limit.
    pub context_window: Option<u32>,
    /// Output token limit.
    pub max_output_tokens: Option<u32>,
}

impl Default for ModelCapabilities {
    /// Streaming text chat and nothing else known.
    fn default() -> Self {
        Self {
            streaming: true,
            vision: None,
            audio_input: None,
            tool_calling: None,
            structured_output: None,
            reasoning: None,
            context_window: None,
            max_output_tokens: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelInfo {
    /// Identifier passed back in [`ChatRequest::model`].
    pub id: String,
    pub display_name: String,
    pub size_bytes: Option<u64>,
    pub family: Option<String>,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
    #[serde(default)]
    pub capabilities: ModelCapabilities,
    /// Transformer shape, when the server reports it (local servers only).
    #[serde(default)]
    pub architecture: Option<ModelArchitecture>,
}

/// Everything a server reports about one installed model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelDetails {
    pub id: String,
    pub family: Option<String>,
    pub families: Vec<String>,
    pub parameter_size: Option<String>,
    pub quantization: Option<String>,
    pub format: Option<String>,
    pub size_bytes: Option<u64>,
    /// RFC 3339 timestamp exactly as the server reported it.
    pub modified_at: Option<String>,
    pub capabilities: ModelCapabilities,
    /// License text, cut to [`MAX_LICENSE_CHARS`] characters.
    pub license: Option<String>,
    /// Transformer shape, when the server reports it; used to estimate the
    /// memory a context window needs.
    #[serde(default)]
    pub architecture: Option<ModelArchitecture>,
}

/// The parts of a model's architecture that decide its KV cache size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelArchitecture {
    pub layers: u32,
    pub kv_heads: u32,
    pub head_dim: u32,
    /// Trained context length in tokens.
    pub context_length: u32,
}

/// A model the server currently holds in memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedModel {
    pub id: String,
    /// Total memory the loaded model occupies.
    pub size_bytes: u64,
    /// The part of `size_bytes` in accelerator memory.
    pub vram_bytes: u64,
}

/// Progress of a model download.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PullEvent {
    /// One status record. `total` and `completed` (bytes) are only present
    /// while a layer downloads.
    #[serde(rename_all = "camelCase")]
    Progress {
        status: String,
        digest: Option<String>,
        total: Option<u64>,
        completed: Option<u64>,
    },
    /// The model is installed. Always the last event of a successful stream.
    Done,
}

/// License text longer than this is cut.
pub const MAX_LICENSE_CHARS: usize = 2000;
/// Longest accepted name of a model to pull, inspect or delete.
pub const MAX_MANAGED_MODEL_LEN: usize = 200;

/// Whether an Ollama server forwards `name` to Ollama's cloud because of the
/// name alone: its tag is `cloud` or ends in `-cloud` (any case), the rule of
/// the server's own `modelref` package. Such a name needs no model on disk.
pub fn is_cloud_model_name(name: &str) -> bool {
    let Some((_, tag)) = name.trim().rsplit_once(':') else {
        return false;
    };
    let tag = tag.trim().to_ascii_lowercase();
    tag == "cloud" || (tag.ends_with("-cloud") && !tag.contains('/'))
}

/// Refuses `name` for a local provider when [`is_cloud_model_name`] holds.
pub(crate) fn refuse_cloud_name(name: &str) -> Result<(), ProviderError> {
    if is_cloud_model_name(name) {
        return Err(cloud_model_refused(name));
    }
    Ok(())
}

pub(crate) fn cloud_model_refused(name: &str) -> ProviderError {
    ProviderError::InvalidRequest(format!(
        "{} runs in Ollama's cloud, not on this computer. Sky does not send chats there \
         through a local provider. Choose a model that is installed here.",
        shorten(name)
    ))
}

/// Checks a model name before it is sent to a server's management API:
/// 1 to 200 characters from `[A-Za-z0-9._:/@+-]`, no leading `/` or `-`, no
/// `..`.
pub fn validate_model_name(name: &str) -> Result<(), ProviderError> {
    let invalid = |msg: &str| Err(ProviderError::InvalidRequest(format!("model name {msg}")));
    if name.is_empty() {
        return invalid("must not be empty");
    }
    if name.chars().count() > MAX_MANAGED_MODEL_LEN {
        return invalid(&format!(
            "must be at most {MAX_MANAGED_MODEL_LEN} characters"
        ));
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"._:/@+-".contains(&b))
    {
        return invalid("may only contain letters, digits and . _ : / @ + -");
    }
    if name.starts_with('/') || name.starts_with('-') {
        return invalid("must not start with '/' or '-'");
    }
    if name.contains("..") {
        return invalid("must not contain '..'");
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProviderKind {
    /// Runs on this machine; works offline.
    Local,
    /// Hosted service; requires network and usually an API key.
    Remote,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderInfo {
    pub id: String,
    pub name: String,
    pub kind: ProviderKind,
    pub endpoint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum ProviderStatus {
    Available { version: Option<String> },
    Unavailable { reason: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_names_follow_the_servers_rule() {
        for name in [
            "gpt-oss:cloud",
            "gpt-oss:120b-cloud",
            "gpt-oss:120B-CLOUD",
            "me/model:cloud ",
            "host:5000/model:20b-cloud",
        ] {
            assert!(is_cloud_model_name(name), "{name}");
        }
        for name in [
            "gpt-oss:20b",
            "cloud",
            "my-cloud",
            "my-cloud:latest",
            "x:cloudy",
            "gpt-oss:cloud:local",
            "host:5000/my-cloud",
        ] {
            assert!(!is_cloud_model_name(name), "{name}");
        }
    }

    fn valid() -> ChatRequest {
        ChatRequest {
            model: "m".into(),
            messages: vec![ChatMessage::new(Role::User, "hi")],
            temperature: Some(0.7),
            max_tokens: Some(256),
            think: None,
            ..ChatRequest::default()
        }
    }

    fn rejected(r: &ChatRequest) -> bool {
        matches!(r.validate(), Err(ProviderError::InvalidRequest(_)))
    }

    #[test]
    fn accepts_a_normal_request() {
        assert!(valid().validate().is_ok());
        let mut r = valid();
        r.temperature = None;
        assert!(r.validate().is_ok());
    }

    #[test]
    fn model_bounds() {
        let mut r = valid();
        r.model = String::new();
        assert!(rejected(&r));
        r.model = "  ".into();
        assert!(rejected(&r));
        r.model = "x".repeat(MAX_MODEL_LEN);
        assert!(r.validate().is_ok());
        r.model = "x".repeat(MAX_MODEL_LEN + 1);
        assert!(rejected(&r));
        // The limit counts characters, not bytes.
        r.model = "é".repeat(MAX_MODEL_LEN);
        assert!(r.validate().is_ok());
    }

    #[test]
    fn message_count_bounds() {
        let mut r = valid();
        r.messages.clear();
        assert!(rejected(&r));
        r.messages = vec![ChatMessage::new(Role::User, "x"); MAX_MESSAGES];
        assert!(r.validate().is_ok());
        r.messages.push(ChatMessage::new(Role::User, "x"));
        assert!(rejected(&r));
    }

    #[test]
    fn content_size_bound() {
        let mut r = valid();
        r.messages = vec![ChatMessage::new(Role::User, "x".repeat(MAX_CONTENT_BYTES))];
        assert!(r.validate().is_ok());
        r.messages.push(ChatMessage::new(Role::User, "x"));
        assert!(rejected(&r));
    }

    #[test]
    fn temperature_bounds() {
        let mut r = valid();
        for ok in [0.0, 1.0, 2.0] {
            r.temperature = Some(ok);
            assert!(r.validate().is_ok(), "{ok}");
        }
        for bad in [-0.1, 2.01, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            r.temperature = Some(bad);
            assert!(rejected(&r), "{bad}");
        }
    }

    #[test]
    fn max_tokens_bounds() {
        let mut r = valid();
        for ok in [1, 4096, MAX_OUTPUT_TOKENS] {
            r.max_tokens = Some(ok);
            assert!(r.validate().is_ok(), "{ok}");
        }
        r.max_tokens = None;
        assert!(r.validate().is_ok());
        for bad in [0, MAX_OUTPUT_TOKENS + 1, u32::MAX] {
            r.max_tokens = Some(bad);
            assert!(rejected(&r), "{bad}");
        }
    }

    #[test]
    fn capabilities_serialize_camel_case_with_null_for_unknown() {
        let json = serde_json::to_value(ModelCapabilities {
            vision: Some(true),
            context_window: Some(8192),
            ..ModelCapabilities::default()
        })
        .unwrap();
        assert_eq!(json["streaming"], true);
        assert_eq!(json["vision"], true);
        assert!(json["audioInput"].is_null());
        assert!(json["toolCalling"].is_null());
        assert!(json["structuredOutput"].is_null());
        assert!(json["reasoning"].is_null());
        assert_eq!(json["contextWindow"], 8192);
        assert!(json["maxOutputTokens"].is_null());
    }

    #[test]
    fn model_names_follow_the_contract() {
        for ok in [
            "llama3",
            "llama3:8b-instruct-q4_K_M",
            "library/llama3.2:latest",
            "hf.co/user/repo-GGUF:Q4_K_M",
            "registry.example.com:5000/ns/m@sha256+x",
            &"a".repeat(200),
        ] {
            assert!(validate_model_name(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            &"a".repeat(201),
            "/abs",
            "-flag",
            "a..b",
            "../x",
            "has space",
            "new\nline",
            "semi;colon",
            "ünï",
            "q?x=1",
            "a#b",
            "a%2e",
        ] {
            let err = validate_model_name(bad).expect_err(bad);
            assert_eq!(err.code(), "invalidRequest", "{bad}");
        }
    }

    #[test]
    fn pull_events_serialize_with_a_type_tag() {
        let progress = serde_json::to_value(PullEvent::Progress {
            status: "pulling abc".into(),
            digest: Some("sha256:abc".into()),
            total: Some(10),
            completed: None,
        })
        .unwrap();
        assert_eq!(
            progress,
            serde_json::json!({"type":"progress","status":"pulling abc","digest":"sha256:abc","total":10,"completed":null})
        );
        assert_eq!(
            serde_json::to_value(PullEvent::Done).unwrap(),
            serde_json::json!({"type":"done"})
        );
    }

    #[test]
    fn reasoning_and_redacted_events_serialize_with_a_type_tag() {
        assert_eq!(
            serde_json::to_value(ChatEvent::Reasoning {
                content: "hm".into()
            })
            .unwrap(),
            serde_json::json!({"type":"reasoning","content":"hm"})
        );
        assert_eq!(
            serde_json::to_value(ChatEvent::Redacted {
                count: 2,
                kinds: vec!["apiKey".into(), "password".into()]
            })
            .unwrap(),
            serde_json::json!({"type":"redacted","count":2,"kinds":["apiKey","password"]})
        );
    }

    #[test]
    fn think_is_optional_and_camel_case() {
        let r: ChatRequest =
            serde_json::from_str(r#"{"model":"m","messages":[{"role":"user","content":"x"}]}"#)
                .unwrap();
        assert_eq!(r.think, None);
        assert!(serde_json::to_value(&r).unwrap().get("think").is_none());
        let r: ChatRequest = serde_json::from_str(
            r#"{"model":"m","messages":[{"role":"user","content":"x"}],"think":true}"#,
        )
        .unwrap();
        assert_eq!(r.think, Some(true));
    }

    /// The signature `mime` must start with.
    fn header(mime: &str) -> Vec<u8> {
        match mime {
            "image/png" => vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A],
            "image/jpeg" => vec![0xFF, 0xD8, 0xFF, 0xE0],
            "image/gif" => b"GIF89a".to_vec(),
            "image/webp" => b"RIFF\x10\0\0\0WEBPVP8 ".to_vec(),
            _ => b"plain".to_vec(),
        }
    }

    /// A `bytes`-long image of type `mime` with a real signature.
    fn image(mime: &str, bytes: usize) -> ImageAttachment {
        let mut data = header(mime);
        data.resize(bytes.max(data.len()), 7);
        ImageAttachment {
            mime_type: mime.into(),
            data: STANDARD.encode(data),
        }
    }

    fn with_images(images: Vec<ImageAttachment>) -> ChatRequest {
        let mut r = valid();
        r.messages[0].images = images;
        r
    }

    #[test]
    fn images_are_optional_camel_case_and_omitted_when_empty() {
        let m: ChatMessage = serde_json::from_str(r#"{"role":"user","content":"x"}"#).unwrap();
        assert!(m.images.is_empty());
        assert_eq!(
            serde_json::to_value(&m).unwrap(),
            serde_json::json!({"role":"user","content":"x"})
        );
        let m: ChatMessage = serde_json::from_str(
            r#"{"role":"user","content":"x","images":[{"mimeType":"image/png","data":"AAAA"}]}"#,
        )
        .unwrap();
        assert_eq!(m.images[0].mime_type, "image/png");
        assert_eq!(
            serde_json::to_value(&m).unwrap()["images"][0],
            serde_json::json!({"mimeType":"image/png","data":"AAAA"})
        );
    }

    #[test]
    fn accepts_allowed_image_types() {
        for mime in ALLOWED_IMAGE_MIME_TYPES {
            assert!(
                with_images(vec![image(mime, 10)]).validate().is_ok(),
                "{mime}"
            );
        }
        let four = vec![image("image/png", 10); MAX_IMAGES_PER_MESSAGE];
        assert!(with_images(four).validate().is_ok());
    }

    #[test]
    fn rejects_other_image_types() {
        for mime in [
            "image/svg+xml",
            "image/bmp",
            "text/plain",
            "",
            "IMAGE/PNG",
            "image/png; x=1",
        ] {
            assert!(rejected(&with_images(vec![image(mime, 10)])), "{mime}");
        }
    }

    #[test]
    fn rejects_bad_base64_and_empty_images() {
        for data in [
            "not base64!",
            "AAA",
            "data:image/png;base64,AAAA",
            "AA AA",
            "",
        ] {
            let img = ImageAttachment {
                mime_type: "image/png".into(),
                data: data.into(),
            };
            assert!(rejected(&with_images(vec![img])), "{data:?}");
        }
    }

    #[test]
    fn image_size_bound_is_ten_mib_decoded() {
        assert!(with_images(vec![image("image/png", MAX_IMAGE_BYTES)])
            .validate()
            .is_ok());
        assert!(rejected(&with_images(vec![image(
            "image/png",
            MAX_IMAGE_BYTES + 1
        )])));
    }

    #[test]
    fn image_count_bound_is_four_per_message() {
        let five = vec![image("image/png", 10); MAX_IMAGES_PER_MESSAGE + 1];
        assert!(rejected(&with_images(five)));
    }

    #[test]
    fn only_user_messages_may_carry_images() {
        let mut r = valid();
        r.messages.push(ChatMessage::new(Role::Assistant, "x"));
        r.messages[1].images = vec![image("image/png", 10)];
        assert!(rejected(&r));
    }

    #[test]
    fn overall_cap_with_images_is_48_mib_and_text_cap_is_unchanged() {
        // Five 10 MiB images in two messages (4 + 1) stay under 48 MiB only
        // while the total is small enough; ten messages would not.
        let big = image("image/png", MAX_IMAGE_BYTES);
        let mut r = valid();
        r.messages = (0..4)
            .map(|_| {
                let mut m = ChatMessage::new(Role::User, "x");
                m.images = vec![big.clone()];
                m
            })
            .collect();
        // 4 x 10 MiB x 4/3 = about 53 MiB of base64 > 48 MiB.
        assert!(rejected(&r));
        r.messages.truncate(3); // about 40 MiB
        assert!(r.validate().is_ok());
        // Text alone is still capped at 4 MiB even with a small image present.
        let mut r = with_images(vec![image("image/png", 10)]);
        r.messages[0].content = "x".repeat(MAX_CONTENT_BYTES + 1);
        assert!(rejected(&r));
    }

    #[test]
    fn image_signature_must_match_the_declared_type() {
        for mime in ALLOWED_IMAGE_MIME_TYPES {
            for other in ALLOWED_IMAGE_MIME_TYPES.iter().filter(|o| **o != mime) {
                let mut img = image(other, 64);
                img.mime_type = mime.into();
                assert!(rejected(&with_images(vec![img])), "{other} as {mime}");
            }
        }
        // Both GIF versions; a GIF header alone is enough.
        let gif87 = ImageAttachment {
            mime_type: "image/gif".into(),
            data: STANDARD.encode(b"GIF87a"),
        };
        assert!(with_images(vec![gif87]).validate().is_ok());
        // Too short to hold the signature.
        let short = ImageAttachment {
            mime_type: "image/webp".into(),
            data: STANDARD.encode(b"RIFF\0\0\0\0WEB"),
        };
        assert!(rejected(&with_images(vec![short])));
        // "RIFF" without "WEBP" (for example a WAV file).
        let wav = ImageAttachment {
            mime_type: "image/webp".into(),
            data: STANDARD.encode(b"RIFF\0\0\0\0WAVEfmt "),
        };
        assert!(rejected(&with_images(vec![wav])));
    }

    #[test]
    fn structure_check_skips_decoding_but_keeps_every_limit() {
        // Valid base64 of the wrong bytes: only the full check notices.
        let mut wrong = image("image/jpeg", 64);
        wrong.mime_type = "image/png".into();
        let r = with_images(vec![wrong]);
        assert!(r.validate_structure().is_ok());
        assert!(rejected(&r));
        // Padding in the middle of the string: only decoding notices.
        let mid_pad = ImageAttachment {
            mime_type: "image/png".into(),
            data: format!("iVBORw0KGgo={}", "A".repeat(4)),
        };
        let r = with_images(vec![mid_pad]);
        assert!(r.validate_structure().is_ok());
        assert!(rejected(&r));
        // Size, type, count and length errors are found without decoding.
        for bad in [
            with_images(vec![image("image/png", MAX_IMAGE_BYTES + 1)]),
            with_images(vec![image("image/bmp", 10)]),
            with_images(vec![image("image/png", 10); MAX_IMAGES_PER_MESSAGE + 1]),
            with_images(vec![ImageAttachment {
                mime_type: "image/png".into(),
                data: "AAA".into(),
            }]),
        ] {
            assert!(matches!(
                bad.validate_structure(),
                Err(ProviderError::InvalidRequest(_))
            ));
        }
    }

    #[test]
    fn padding_only_ends_the_string_even_across_decode_steps() {
        // A padded group exactly at the end of the first decode step, with
        // more data after it, must be refused.
        let first = STANDARD.encode(header("image/png"));
        let mut data = first.clone();
        data.push_str(&"A".repeat(DECODE_CHUNK_CHARS - first.len() - 4));
        data.push_str("AA==");
        data.push_str("AAAA");
        assert_eq!(data.len() % 4, 0);
        let img = ImageAttachment {
            mime_type: "image/png".into(),
            data,
        };
        assert!(rejected(&with_images(vec![img])));
        // A long, valid image spanning several steps is accepted.
        assert!(
            with_images(vec![image("image/png", DECODE_CHUNK_CHARS * 3 + 1)])
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn oversized_requests_are_refused_before_decoding() {
        // Invalid base64 at the end of an over-limit request: the size error
        // wins because the running total stops the check first.
        let big = image("image/png", MAX_IMAGE_BYTES);
        let mut r = valid();
        r.messages = (0..5)
            .map(|_| {
                let mut m = ChatMessage::new(Role::User, "x");
                m.images = vec![big.clone()];
                m
            })
            .collect();
        r.messages[4].images[0].data = "!!!!".into();
        match r.validate() {
            Err(ProviderError::InvalidRequest(msg)) => assert!(msg.contains("request exceeds")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn adjacent_system_messages_are_merged() {
        let msgs = vec![
            ChatMessage::new(Role::System, "a"),
            ChatMessage::new(Role::System, "b"),
            ChatMessage::new(Role::User, "u"),
            ChatMessage::new(Role::System, "c"),
            ChatMessage::new(Role::System, "d"),
            ChatMessage::new(Role::System, "e"),
            ChatMessage::new(Role::Assistant, "x"),
        ];
        let out: Vec<(Role, String)> = merge_system_runs(&msgs)
            .into_iter()
            .map(|m| (m.role, m.content.into_owned()))
            .collect();
        assert_eq!(
            out,
            vec![
                (Role::System, "a\n\nb".to_owned()),
                (Role::User, "u".to_owned()),
                (Role::System, "c\n\nd\n\ne".to_owned()),
                (Role::Assistant, "x".to_owned()),
            ]
        );
        // A single system message stays borrowed.
        let one = [ChatMessage::new(Role::System, "s")];
        assert!(matches!(
            merge_system_runs(&one)[0].content,
            std::borrow::Cow::Borrowed("s")
        ));
    }

    #[test]
    fn usage_serializes_camel_case() {
        let json = serde_json::to_value(Usage {
            eval_duration_ms: Some(5),
            ..Usage::default()
        })
        .unwrap();
        assert_eq!(json["evalDurationMs"], 5);
        assert!(json["totalDurationMs"].is_null());
    }

    // ----- ADR 0010: audio, tool calls, tool results, tools, response format -----

    fn clip(mime: &str, head: &[u8], bytes: usize) -> AudioAttachment {
        let mut data = head.to_vec();
        data.resize(bytes.max(data.len()), 7);
        AudioAttachment {
            mime_type: mime.into(),
            data: STANDARD.encode(data),
        }
    }

    fn with_audio(audio: Vec<AudioAttachment>) -> ChatRequest {
        let mut r = valid();
        r.messages[0].audio = audio;
        r
    }

    fn weather() -> ToolDefinition {
        ToolDefinition {
            name: "get_weather".into(),
            description: "Weather of a city.".into(),
            parameters: serde_json::json!({"type": "object", "properties": {"city": {"type": "string"}}}),
        }
    }

    fn call(id: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: "get_weather".into(),
            arguments: serde_json::json!({"city": "Oslo"}),
            signature: None,
        }
    }

    /// user, assistant calling `ids`, one result per id, user.
    fn tool_turn(ids: &[&str]) -> ChatRequest {
        let mut r = valid();
        r.tools = vec![weather()];
        r.messages.push(ChatMessage::assistant_tool_calls(
            "",
            ids.iter().map(|id| call(id)).collect(),
        ));
        for id in ids {
            r.messages.push(ChatMessage::tool_result(*id, "sunny"));
        }
        r.messages.push(ChatMessage::new(Role::User, "thanks"));
        r
    }

    #[test]
    fn accepts_allowed_audio_types_with_real_signatures() {
        for (mime, head) in [
            ("audio/wav", &b"RIFF\0\0\0\0WAVEfmt "[..]),
            ("audio/mpeg", &b"ID3\x04\0"[..]),
            ("audio/mpeg", &[0xFF, 0xFB, 0x90, 0x64][..]),
            ("audio/ogg", &b"OggS\0\x02"[..]),
            ("audio/flac", &b"fLaC\0\0\0\x22"[..]),
        ] {
            assert!(
                with_audio(vec![clip(mime, head, 32)]).validate().is_ok(),
                "{mime}"
            );
        }
        let four = vec![clip("audio/ogg", b"OggS", 8); MAX_AUDIO_PER_MESSAGE];
        assert!(with_audio(four).validate().is_ok());
    }

    #[test]
    fn rejects_bad_audio() {
        // Other types, mismatched signatures, AAC ADTS declared as MP3.
        for (mime, head) in [
            ("audio/webm", &b"\x1A\x45\xDF\xA3"[..]),
            ("audio/x-wav", &b"RIFF\0\0\0\0WAVE"[..]),
            ("audio/wav", &b"RIFF\0\0\0\0WEBPVP8 "[..]),
            ("audio/flac", &b"OggS"[..]),
            ("audio/mpeg", &[0xFF, 0xF1, 0x50, 0x80][..]),
            ("image/png", &b"OggS"[..]),
        ] {
            assert!(rejected(&with_audio(vec![clip(mime, head, 32)])), "{mime}");
        }
        let five = vec![clip("audio/ogg", b"OggS", 8); MAX_AUDIO_PER_MESSAGE + 1];
        assert!(rejected(&with_audio(five)));
        assert!(
            with_audio(vec![clip("audio/ogg", b"OggS", MAX_AUDIO_BYTES)])
                .validate()
                .is_ok()
        );
        assert!(rejected(&with_audio(vec![clip(
            "audio/ogg",
            b"OggS",
            MAX_AUDIO_BYTES + 1
        )])));
        let empty = AudioAttachment {
            mime_type: "audio/ogg".into(),
            data: String::new(),
        };
        assert!(rejected(&with_audio(vec![empty])));
    }

    #[test]
    fn audio_counts_towards_the_attachment_cap() {
        let big = clip("audio/ogg", b"OggS", MAX_AUDIO_BYTES);
        let mut r = valid();
        r.messages = (0..4)
            .map(|_| {
                let mut m = ChatMessage::new(Role::User, "x");
                m.audio = vec![big.clone()];
                m
            })
            .collect();
        assert!(rejected(&r));
        r.messages.truncate(3);
        assert!(r.validate().is_ok());
    }

    #[test]
    fn fields_are_limited_to_their_roles() {
        let ogg = clip("audio/ogg", b"OggS", 8);
        let mut r = valid();
        r.messages.push(ChatMessage::new(Role::Assistant, "x"));
        r.messages[1].audio = vec![ogg.clone()];
        assert!(rejected(&r), "audio on assistant");

        let mut r = valid();
        r.messages[0].tool_calls = vec![call("a")];
        assert!(rejected(&r), "tool calls on user");

        let mut r = valid();
        r.messages[0].tool_call_id = Some("a".into());
        assert!(rejected(&r), "call id on user");

        let mut r = valid();
        r.messages[0].tool_error = true;
        assert!(rejected(&r), "error flag on user");

        let mut r = tool_turn(&["a"]);
        r.messages[2].tool_call_id = None;
        assert!(rejected(&r), "tool message without id");

        let mut r = tool_turn(&["a"]);
        r.messages[2].images = vec![image("image/png", 10)];
        assert!(rejected(&r), "image on tool message");

        let mut r = valid();
        r.messages.insert(0, ChatMessage::new(Role::System, "s"));
        r.messages[0].audio = vec![ogg];
        assert!(rejected(&r), "audio on system");
    }

    #[test]
    fn tool_turns_must_be_answered_directly_and_exactly_once() {
        assert!(tool_turn(&["a"]).validate().is_ok());
        assert!(tool_turn(&["a", "b", "c"]).validate().is_ok());

        // Results may come in any order.
        let mut r = tool_turn(&["a", "b"]);
        r.messages.swap(2, 3);
        assert!(r.validate().is_ok());

        // Missing result, also at the end of the request.
        let mut r = tool_turn(&["a", "b"]);
        r.messages.remove(3);
        assert!(rejected(&r));
        let mut r = tool_turn(&["a"]);
        r.messages.truncate(2);
        assert!(rejected(&r));

        // A result twice, or for an unknown call, or after another message.
        let mut r = tool_turn(&["a"]);
        r.messages.insert(3, ChatMessage::tool_result("a", "again"));
        assert!(rejected(&r));
        let mut r = tool_turn(&["a"]);
        r.messages[2].tool_call_id = Some("zzz".into());
        assert!(rejected(&r));
        let mut r = tool_turn(&["a"]);
        r.messages
            .insert(2, ChatMessage::new(Role::User, "between"));
        assert!(rejected(&r));
        // A result with no assistant turn at all.
        let mut r = valid();
        r.messages.push(ChatMessage::tool_result("a", "x"));
        assert!(rejected(&r));

        // Ids must be unique within a message.
        let mut r = tool_turn(&["a", "b"]);
        r.messages[1].tool_calls[1].id = "a".into();
        assert!(rejected(&r));
    }

    #[test]
    fn tool_calls_are_checked() {
        for bad_id in [
            "",
            "has space",
            "tab\t",
            "ünï",
            &"x".repeat(MAX_TOOL_CALL_ID_LEN + 1),
        ] {
            let mut r = tool_turn(&["a"]);
            r.messages[1].tool_calls[0].id = bad_id.into();
            r.messages[2].tool_call_id = Some(bad_id.into());
            assert!(rejected(&r), "{bad_id:?}");
        }
        for bad_name in ["", "a.b", "a b", "ü", &"n".repeat(MAX_TOOL_NAME_LEN + 1)] {
            let mut r = tool_turn(&["a"]);
            r.messages[1].tool_calls[0].name = bad_name.into();
            assert!(rejected(&r), "{bad_name:?}");
        }
        // Arguments: an object or unparsed text, nothing else.
        for bad in [
            serde_json::json!(1),
            serde_json::json!([1]),
            serde_json::json!(null),
        ] {
            let mut r = tool_turn(&["a"]);
            r.messages[1].tool_calls[0].arguments = bad.clone();
            assert!(rejected(&r), "{bad}");
        }
        let mut r = tool_turn(&["a"]);
        r.messages[1].tool_calls[0].arguments = serde_json::json!("{broken");
        assert!(r.validate().is_ok());
        // Too deep and too large.
        let mut deep = serde_json::json!(1);
        for _ in 0..MAX_JSON_DEPTH {
            deep = serde_json::json!({ "a": deep });
        }
        let mut r = tool_turn(&["a"]);
        r.messages[1].tool_calls[0].arguments = deep;
        assert!(rejected(&r));
        let mut r = tool_turn(&["a"]);
        r.messages[1].tool_calls[0].arguments =
            serde_json::json!({ "x": "y".repeat(MAX_TOOL_ARGUMENTS_BYTES) });
        assert!(rejected(&r));
        // At most 64 calls per message.
        let ids: Vec<String> = (0..=MAX_TOOL_CALLS_PER_MESSAGE)
            .map(|i| format!("c{i}"))
            .collect();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        assert!(rejected(&tool_turn(&refs)));
        assert!(tool_turn(&refs[..MAX_TOOL_CALLS_PER_MESSAGE])
            .validate()
            .is_ok());
    }

    #[test]
    fn tool_call_text_counts_towards_the_content_cap() {
        let mut r = tool_turn(&["a"]);
        r.messages[1].tool_calls[0].arguments = serde_json::json!({});
        r.messages[2].content.clear();
        r.messages[3].content.clear();
        // Tool text: call id "a" (1) + name (11) + "{}" (2) + result id (1).
        r.messages[0].content = "x".repeat(MAX_CONTENT_BYTES - 15);
        assert!(r.validate().is_ok());
        r.messages[0].content.push('x');
        assert!(rejected(&r));
    }

    #[test]
    fn tool_definitions_are_checked() {
        let mut r = valid();
        r.tools = vec![weather()];
        assert!(r.validate().is_ok());

        type Change = Box<dyn Fn(&mut ToolDefinition)>;
        let cases: Vec<(&str, Change)> = vec![
            ("bad name", Box::new(|t| t.name = "get weather".into())),
            (
                "empty description",
                Box::new(|t| t.description = " ".into()),
            ),
            (
                "long description",
                Box::new(|t| t.description = "d".repeat(MAX_TOOL_DESCRIPTION_CHARS + 1)),
            ),
            (
                "not an object",
                Box::new(|t| t.parameters = serde_json::json!(true)),
            ),
            (
                "root type not object",
                Box::new(|t| t.parameters = serde_json::json!({"type": "string"})),
            ),
            (
                "huge schema",
                Box::new(|t| {
                    t.parameters = serde_json::json!({
                        "type": "object",
                        "description": "d".repeat(MAX_SCHEMA_BYTES)
                    })
                }),
            ),
            (
                "deep schema",
                Box::new(|t| {
                    let mut v = serde_json::json!({"type": "string"});
                    for _ in 0..MAX_JSON_DEPTH {
                        v = serde_json::json!({"type": "object", "properties": {"a": v}});
                    }
                    t.parameters = v;
                }),
            ),
        ];
        for (what, change) in cases {
            let mut tool = weather();
            change(&mut tool);
            let mut r = valid();
            r.tools = vec![tool];
            assert!(rejected(&r), "{what}");
        }
        // Duplicates and the count limit.
        let mut r = valid();
        r.tools = vec![weather(), weather()];
        assert!(rejected(&r));
        r.tools = (0..=MAX_TOOLS)
            .map(|i| ToolDefinition {
                name: format!("t{i}"),
                ..weather()
            })
            .collect();
        assert!(rejected(&r));
        r.tools.truncate(MAX_TOOLS);
        assert!(r.validate().is_ok());
        // The shared budget: many large but individually valid schemas.
        let big = serde_json::json!({"type": "object", "description": "d".repeat(MAX_SCHEMA_BYTES - 100)});
        r.tools = (0..20)
            .map(|i| ToolDefinition {
                name: format!("t{i}"),
                parameters: big.clone(),
                ..weather()
            })
            .collect();
        assert!(rejected(&r));
    }

    #[test]
    fn response_formats_are_checked() {
        let mut r = valid();
        r.response_format = Some(ResponseFormat::Json);
        assert!(r.validate().is_ok());
        r.response_format = Some(ResponseFormat::JsonSchema {
            name: "answer".into(),
            schema: serde_json::json!({"type": "object"}),
            strict: false,
        });
        assert!(r.validate().is_ok());
        for (name, schema) in [
            ("", serde_json::json!({})),
            ("has space", serde_json::json!({})),
            ("ok", serde_json::json!("not a schema")),
            ("ok", serde_json::json!({"d": "x".repeat(MAX_SCHEMA_BYTES)})),
        ] {
            r.response_format = Some(ResponseFormat::JsonSchema {
                name: name.into(),
                schema,
                strict: false,
            });
            assert!(rejected(&r), "{name:?}");
        }
    }

    #[test]
    fn new_fields_keep_the_old_wire_shape_and_use_camel_case() {
        // A plain request serializes exactly as before ADR 0010.
        let plain = serde_json::to_value(valid()).unwrap();
        assert_eq!(
            plain,
            serde_json::json!({"model":"m","messages":[{"role":"user","content":"hi"}],
                               "temperature":0.699999988079071,"maxTokens":256})
        );
        let r = tool_turn(&["a"]);
        let json = serde_json::to_value(&r).unwrap();
        assert_eq!(
            json["messages"][1],
            serde_json::json!({"role":"assistant","content":"",
                "toolCalls":[{"id":"a","name":"get_weather","arguments":{"city":"Oslo"}}]})
        );
        assert_eq!(
            serde_json::to_value(ChatMessage::tool_error("a", "no")).unwrap(),
            serde_json::json!({"role":"tool","content":"no","toolCallId":"a","toolError":true})
        );
        assert_eq!(json["tools"][0]["name"], "get_weather");
        assert_eq!(
            serde_json::to_value(ResponseFormat::Json).unwrap(),
            serde_json::json!({"type":"json"})
        );
        assert_eq!(
            serde_json::to_value(ResponseFormat::JsonSchema {
                name: "n".into(),
                schema: serde_json::json!({}),
                strict: true
            })
            .unwrap(),
            serde_json::json!({"type":"jsonSchema","name":"n","schema":{},"strict":true})
        );
        // And everything parses back.
        let back: ChatRequest = serde_json::from_value(json).unwrap();
        assert_eq!(back, r);
        let from_ui: ChatRequest = serde_json::from_str(
            r#"{"model":"m","messages":[{"role":"user","content":"x","audio":[{"mimeType":"audio/ogg","data":"T2dnUw=="}]}],
                "responseFormat":{"type":"jsonSchema","name":"n","schema":{"type":"object"}}}"#,
        )
        .unwrap();
        assert_eq!(from_ui.messages[0].audio[0].mime_type, "audio/ogg");
        assert!(from_ui.validate().is_ok());
    }

    #[test]
    fn json_helpers_measure_depth_and_length() {
        assert!(json_depth_at_most(&serde_json::json!(1), 1));
        assert!(!json_depth_at_most(&serde_json::json!({"a": 1}), 1));
        assert!(json_depth_at_most(&serde_json::json!({"a": [1]}), 3));
        assert!(!json_depth_at_most(&serde_json::json!({"a": [[1]]}), 3));
        for v in [
            serde_json::json!({"a": [1, "é\n", null]}),
            serde_json::json!("x"),
            serde_json::json!({}),
        ] {
            assert_eq!(json_len(&v), serde_json::to_string(&v).unwrap().len());
        }
    }

    #[test]
    fn audio_support_is_checked_per_provider() {
        let r = with_audio(vec![clip("audio/ogg", b"OggS", 8)]);
        let none = r.check_audio_support("P", &[]).unwrap_err();
        assert_eq!(none.code(), "unsupported");
        assert!(none.to_string().contains("does not accept audio"));
        let some = r.check_audio_support("P", &["audio/wav"]).unwrap_err();
        assert!(some.to_string().contains("audio/ogg"));
        assert!(r.check_audio_support("P", &["audio/ogg"]).is_ok());
        assert!(valid().check_audio_support("P", &[]).is_ok());
    }

    #[test]
    fn tool_messages_carry_their_tool_name_when_merged() {
        let r = tool_turn(&["a"]);
        let out = merge_system_runs(&r.messages);
        assert_eq!(out[2].tool_name, Some("get_weather"));
        assert_eq!(out[1].tool_name, None);
        assert_eq!(tool_name_for(&r.messages, 2), Some("get_weather"));
        assert_eq!(tool_name_for(&r.messages, 0), None);
    }
}
