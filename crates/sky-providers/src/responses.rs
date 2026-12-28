//! Body and stream of OpenAI's Responses API (`POST responses`). The
//! connection, keys and limits are the business of
//! [`crate::openai_compat::OpenAiCompatProvider`].
//!
//! Nothing is stored at the service (`store: false`), so every request
//! carries the whole conversation. Reasoning a model did before a tool call
//! comes back encrypted; it travels as the [`ToolCall::signature`] of that
//! call and is sent back with it.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::http::{self, invalid_response, ErrorContext};
use crate::sse::SseEvent;
use crate::sse_stream::SseHandler;
use crate::tool_stream::{parse_arguments, ToolCalls};
use crate::types::{merge_system_runs, OutgoingMessage};
use crate::{
    ChatEvent, ChatRequest, ProviderError, ResponseFormat, Role, ToolCall, ToolDefinition, Usage,
};

/// Most encrypted reasoning kept for one call; more fails the reply rather
/// than growing without bound.
const MAX_REASONING_BYTES: usize = 4 * 1024 * 1024;

#[derive(Serialize)]
pub(crate) struct Body<'a> {
    model: &'a str,
    input: Vec<Item<'a>>,
    stream: bool,
    /// The service keeps responses for 30 days otherwise.
    store: bool,
    include: [&'static str; 1],
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning: Option<Reasoning>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<Tool<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<Text<'a>>,
}

#[derive(Serialize)]
struct Reasoning {
    summary: &'static str,
}

#[derive(Serialize)]
struct Tool<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    name: &'a str,
    description: &'a str,
    parameters: &'a Value,
    /// Left out, the service would rewrite the schema to its strict form.
    strict: bool,
}

#[derive(Serialize)]
struct Text<'a> {
    format: Format<'a>,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Format<'a> {
    JsonObject,
    JsonSchema {
        name: &'a str,
        schema: &'a Value,
        strict: bool,
    },
}

#[derive(Serialize)]
#[serde(untagged)]
enum Item<'a> {
    Message {
        role: Role,
        content: Content<'a>,
    },
    Call {
        #[serde(rename = "type")]
        kind: &'static str,
        call_id: &'a str,
        name: &'a str,
        arguments: Cow<'a, str>,
    },
    CallOutput {
        #[serde(rename = "type")]
        kind: &'static str,
        call_id: &'a str,
        output: Cow<'a, str>,
    },
    Reasoning(ReasoningItem),
}

#[derive(Serialize)]
#[serde(untagged)]
enum Content<'a> {
    Text(Cow<'a, str>),
    Parts(Vec<Part<'a>>),
}

#[derive(Serialize)]
#[serde(tag = "type")]
enum Part<'a> {
    #[serde(rename = "input_text")]
    Text { text: Cow<'a, str> },
    #[serde(rename = "input_image")]
    Image {
        image_url: String,
        detail: &'static str,
    },
    #[serde(rename = "input_audio")]
    Audio { audio_url: String },
}

/// What a later request needs of a reasoning item. The summary is text for
/// people and is left empty.
#[derive(Serialize, Deserialize)]
struct ReasoningItem {
    #[serde(rename = "type")]
    kind: String,
    id: String,
    #[serde(default, skip_deserializing)]
    summary: [(); 0],
    encrypted_content: String,
}

pub(crate) fn body(request: &ChatRequest) -> Body<'_> {
    let mut input = Vec::with_capacity(request.messages.len());
    for message in merge_system_runs(&request.messages) {
        push_items(message, &mut input);
    }
    Body {
        model: &request.model,
        input,
        stream: true,
        store: false,
        include: ["reasoning.encrypted_content"],
        reasoning: (request.think == Some(true)).then_some(Reasoning { summary: "auto" }),
        temperature: request.temperature,
        max_output_tokens: request.output_limit(),
        tools: request.tools.iter().map(tool).collect(),
        text: request.response_format.as_ref().map(|f| Text {
            format: match f {
                ResponseFormat::Json => Format::JsonObject,
                ResponseFormat::JsonSchema {
                    name,
                    schema,
                    strict,
                } => Format::JsonSchema {
                    name,
                    schema,
                    strict: *strict,
                },
            },
        }),
    }
}

fn tool(t: &ToolDefinition) -> Tool<'_> {
    Tool {
        kind: "function",
        name: &t.name,
        description: &t.description,
        parameters: &t.parameters,
        strict: false,
    }
}

/// One message becomes one item, except an assistant turn with calls: its
/// text, then each call after the reasoning that led to it.
fn push_items<'a>(m: OutgoingMessage<'a>, input: &mut Vec<Item<'a>>) {
    if m.role == Role::Tool {
        input.push(Item::CallOutput {
            kind: "function_call_output",
            call_id: m.source.tool_call_id.as_deref().unwrap_or_default(),
            output: m.content,
        });
        return;
    }
    let calls = &m.source.tool_calls;
    let data_url = |mime: &str, data: &str| format!("data:{mime};base64,{data}");
    if !m.images.is_empty() || !m.source.audio.is_empty() {
        let mut parts = Vec::new();
        if !m.content.is_empty() {
            parts.push(Part::Text { text: m.content });
        }
        parts.extend(m.images.iter().map(|i| Part::Image {
            image_url: data_url(&i.mime_type, &i.data),
            detail: "auto",
        }));
        parts.extend(m.source.audio.iter().map(|a| Part::Audio {
            audio_url: data_url(&a.mime_type, &a.data),
        }));
        input.push(Item::Message {
            role: m.role,
            content: Content::Parts(parts),
        });
    } else if !m.content.is_empty() || calls.is_empty() {
        input.push(Item::Message {
            role: m.role,
            content: Content::Text(m.content),
        });
    }
    for call in calls {
        // Another service's signature does not parse and stays out.
        let reasoning = call
            .signature
            .as_deref()
            .and_then(|s| serde_json::from_str::<Vec<ReasoningItem>>(s).ok());
        input.extend(reasoning.into_iter().flatten().map(Item::Reasoning));
        input.push(Item::Call {
            kind: "function_call",
            call_id: &call.id,
            name: &call.name,
            arguments: match &call.arguments {
                // Unparsed text the model produced goes back as is.
                Value::String(raw) => Cow::Borrowed(raw.as_str()),
                other => Cow::Owned(other.to_string()),
            },
        });
    }
}

/// Turns the stream's events into [`ChatEvent`]s.
pub(crate) struct EventHandler {
    provider: String,
    calls: ToolCalls,
    called: bool,
    /// Reasoning items since the last call.
    reasoning: Vec<ReasoningItem>,
    reasoning_bytes: usize,
    summary_parts: u32,
}

#[derive(Deserialize)]
struct Event {
    #[serde(rename = "type")]
    kind: String,
    delta: Option<String>,
    item: Option<Value>,
    response: Option<Response>,
    // Of `error` events.
    code: Option<String>,
    message: Option<String>,
    error: Option<ApiError>,
}

#[derive(Deserialize)]
struct Response {
    usage: Option<ApiUsage>,
    error: Option<ApiError>,
    incomplete_details: Option<IncompleteDetails>,
}

#[derive(Deserialize)]
struct ApiError {
    code: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct IncompleteDetails {
    reason: Option<String>,
}

#[derive(Deserialize)]
struct ApiUsage {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    input_tokens_details: Option<InputDetails>,
    output_tokens_details: Option<OutputDetails>,
}

#[derive(Deserialize)]
struct InputDetails {
    cached_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct OutputDetails {
    reasoning_tokens: Option<u64>,
}

impl From<ApiUsage> for Usage {
    fn from(u: ApiUsage) -> Self {
        Self {
            prompt_tokens: u.input_tokens,
            completion_tokens: u.output_tokens,
            cached_tokens: u.input_tokens_details.and_then(|d| d.cached_tokens),
            reasoning_tokens: u.output_tokens_details.and_then(|d| d.reasoning_tokens),
            ..Self::default()
        }
    }
}

#[derive(Deserialize)]
struct FunctionCall {
    call_id: String,
    name: String,
    #[serde(default)]
    arguments: String,
}

impl EventHandler {
    pub(crate) fn new(provider: &str) -> Self {
        Self {
            provider: provider.to_owned(),
            calls: ToolCalls::new(provider),
            called: false,
            reasoning: Vec::new(),
            reasoning_bytes: 0,
            summary_parts: 0,
        }
    }

    fn error(&self, code: Option<&str>, message: Option<&str>) -> ProviderError {
        // The HTTP status the same failure has before a stream starts.
        let status = match code {
            Some("rate_limit_exceeded" | "insufficient_quota") => 429,
            Some("context_length_exceeded") => 400,
            Some("invalid_api_key") => 401,
            _ => {
                return ProviderError::Upstream {
                    provider: self.provider.clone(),
                    message: message
                        .unwrap_or("unknown error")
                        .chars()
                        .take(300)
                        .collect(),
                }
            }
        };
        let body = serde_json::json!({"error": {"code": code, "message": message}}).to_string();
        let ctx = ErrorContext {
            provider: &self.provider,
            model: None,
            secret: None,
            limits: None,
        };
        http::classify(&ctx, status, &body, None)
    }

    fn on_item(&mut self, item: Value) -> Result<Vec<ChatEvent>, ProviderError> {
        let bad = |e| invalid_response(&self.provider, format!("bad stream item: {e}"));
        match item.get("type").and_then(Value::as_str) {
            Some("function_call") => {
                let call: FunctionCall = serde_json::from_value(item).map_err(bad)?;
                let signature = (!self.reasoning.is_empty())
                    .then(|| serde_json::to_string(&self.reasoning))
                    .transpose()
                    .map_err(bad)?;
                self.reasoning.clear();
                self.called = true;
                let arguments = parse_arguments(&call.arguments);
                let call: ToolCall =
                    self.calls
                        .complete(Some(call.call_id), call.name, arguments, signature)?;
                Ok(vec![ChatEvent::ToolCall(call)])
            }
            Some("reasoning") => {
                // Without the encrypted text it is only an id the service
                // does not know, because it stores nothing.
                if let Ok(item) = serde_json::from_value::<ReasoningItem>(item) {
                    self.reasoning_bytes += item.encrypted_content.len();
                    if self.reasoning_bytes > MAX_REASONING_BYTES {
                        return Err(invalid_response(
                            &self.provider,
                            "the reasoning data is too large",
                        ));
                    }
                    self.reasoning.push(item);
                }
                Ok(Vec::new())
            }
            _ => Ok(Vec::new()),
        }
    }

    fn done(&self, response: Option<Response>) -> ChatEvent {
        let (usage, incomplete) = response
            .map(|r| (r.usage, r.incomplete_details.and_then(|d| d.reason)))
            .unwrap_or_default();
        let reason = match incomplete.as_deref() {
            Some("max_output_tokens") => "length",
            Some(other) => other,
            None if self.called => "tool_calls",
            None => "stop",
        };
        ChatEvent::Done {
            finish_reason: Some(reason.to_owned()),
            usage: usage.map(Into::into),
        }
    }
}

impl SseHandler for EventHandler {
    fn on_event(&mut self, event: SseEvent) -> Result<Vec<ChatEvent>, ProviderError> {
        let data = event.data.trim();
        if data.is_empty() || data == "[DONE]" {
            return Ok(Vec::new());
        }
        let event: Event = serde_json::from_str(data)
            .map_err(|e| invalid_response(&self.provider, format!("bad stream event: {e}")))?;
        let delta = event.delta.filter(|d| !d.is_empty());
        Ok(match event.kind.as_str() {
            // A refusal is the model's answer in its own words.
            "response.output_text.delta" | "response.refusal.delta" => delta
                .map(|content| ChatEvent::Delta { content })
                .into_iter()
                .collect(),
            "response.reasoning_summary_text.delta" | "response.reasoning_text.delta" => delta
                .map(|content| ChatEvent::Reasoning { content })
                .into_iter()
                .collect(),
            "response.reasoning_summary_part.added" => {
                self.summary_parts += 1;
                if self.summary_parts == 1 {
                    Vec::new()
                } else {
                    vec![ChatEvent::Reasoning {
                        content: "\n\n".into(),
                    }]
                }
            }
            "response.output_item.done" => match event.item {
                Some(item) => self.on_item(item)?,
                None => Vec::new(),
            },
            "response.completed" | "response.incomplete" => vec![self.done(event.response)],
            "response.failed" => {
                let error = event.response.and_then(|r| r.error);
                let (code, message) = error.map(|e| (e.code, e.message)).unwrap_or_default();
                return Err(self.error(code.as_deref(), message.as_deref()));
            }
            "error" => {
                // The reference has the fields at the top, some servers nest
                // them like an HTTP error body.
                let error = event.error.unwrap_or(ApiError {
                    code: event.code,
                    message: event.message,
                });
                return Err(self.error(error.code.as_deref(), error.message.as_deref()));
            }
            // Everything else repeats or announces the above.
            _ => Vec::new(),
        })
    }

    fn on_end(&mut self) -> Result<Vec<ChatEvent>, ProviderError> {
        Ok(Vec::new())
    }
}
