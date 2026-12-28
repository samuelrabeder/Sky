//! Provider for the Anthropic Messages API.

use std::borrow::Cow;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::stream::StreamExt;
use reqwest::header::HeaderValue;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::http::{
    self, build_client, join, json_body, parse_base_url, read_json, send_checked, with_json,
    ErrorContext, Secret, DEFAULT_FIRST_CHUNK_TIMEOUT, DEFAULT_IDLE_TIMEOUT, LIST_TIMEOUT,
};
use crate::limits::LimitStore;
use crate::retry::{retry_initial, RetryPolicy};
use crate::sse::SseEvent;
use crate::sse_stream::{sse_chat_stream, SseHandler};
use crate::tool_stream::ToolCalls;
use crate::types::object_arguments;
use crate::{
    ChatEvent, ChatMessage, ChatRequest, ChatStream, ModelCapabilities, ModelInfo, Provider,
    ProviderError, ProviderInfo, ProviderKind, ProviderStatus, RateLimits, ResponseFormat, Role,
    Usage,
};

pub const DEFAULT_BASE_URL: &str = "https://api.anthropic.com/v1";
pub const PROVIDER_ID: &str = "anthropic";
const PROVIDER_NAME: &str = "Anthropic";
const API_VERSION: &str = "2023-06-01";
/// Used when the request does not set a limit; the API requires one.
pub const DEFAULT_MAX_TOKENS: u32 = 4096;
/// Reasoning counts towards the limit, so more is needed with it.
const DEFAULT_MAX_TOKENS_THINKING: u32 = 16_000;
/// Highest temperature the Messages API accepts.
const MAX_API_TEMPERATURE: f32 = 1.0;
/// Largest image the provider sends, counted as base64 characters. The
/// Messages API documents a 5 MB limit per image; this assumes the limit is
/// measured on the base64 string and means 5 MiB (5,242,880 bytes). Counting
/// base64 is the stricter reading, so every image is also under 5 MiB
/// decoded. Not verified against the live API.
pub const MAX_IMAGE_BASE64_BYTES: usize = 5 * 1024 * 1024;
const PAGE_SIZE: u32 = 1000;
/// Safety bound on model list pagination.
const MAX_PAGES: usize = 20;

pub struct AnthropicProvider {
    id: String,
    name: String,
    client: reqwest::Client,
    base_url: Url,
    secret: Option<Secret>,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
    retry: RetryPolicy,
    limits: LimitStore,
}

impl fmt::Debug for AnthropicProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnthropicProvider")
            .field("id", &self.id)
            .field("endpoint", &self.base_url.as_str())
            .field("has_api_key", &self.secret.is_some())
            .finish_non_exhaustive()
    }
}

impl AnthropicProvider {
    /// Creates a provider for `base_url` (normally [`DEFAULT_BASE_URL`]).
    /// Plain `http` is only accepted for loopback hosts. Without a key every
    /// call fails with an `auth` error.
    pub fn new(base_url: &str, api_key: Option<String>) -> Result<Self, ProviderError> {
        let base_url = parse_base_url(base_url, PROVIDER_NAME, true)?;
        let client = build_client(&base_url)?;
        let secret = api_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
            .map(Secret::parse)
            .transpose()?;
        Ok(Self {
            id: PROVIDER_ID.into(),
            name: PROVIDER_NAME.into(),
            client,
            base_url,
            secret,
            first_chunk_timeout: DEFAULT_FIRST_CHUNK_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            retry: RetryPolicy::default(),
            limits: LimitStore::default(),
        })
    }

    /// Overrides the provider id and display name (several instances may
    /// coexist).
    #[must_use]
    pub fn with_identity(mut self, id: impl Into<String>, name: impl Into<String>) -> Self {
        self.id = id.into();
        self.name = name.into();
        self
    }

    #[must_use]
    pub fn with_stream_timeouts(mut self, first_chunk: Duration, idle: Duration) -> Self {
        self.first_chunk_timeout = first_chunk;
        self.idle_timeout = idle;
        self
    }

    #[must_use]
    pub fn with_retry_policy(mut self, policy: RetryPolicy) -> Self {
        self.retry = policy;
        self
    }

    fn ctx<'a>(&'a self, model: Option<&'a str>) -> ErrorContext<'a> {
        ErrorContext {
            provider: &self.name,
            model,
            secret: self.secret.as_ref(),
            limits: Some(&self.limits),
        }
    }

    fn authorize(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let request = request.header("anthropic-version", HeaderValue::from_static(API_VERSION));
        match &self.secret {
            Some(secret) => request.header("x-api-key", secret.header_value()),
            None => request,
        }
    }

    fn require_key(&self) -> Result<(), ProviderError> {
        if self.secret.is_none() {
            return Err(ProviderError::Auth {
                provider: self.name.clone(),
                message: "API key missing".into(),
            });
        }
        Ok(())
    }
}

#[async_trait]
impl Provider for AnthropicProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: ProviderKind::Remote,
            endpoint: self.base_url.to_string(),
        }
    }

    fn rate_limits(&self) -> Option<RateLimits> {
        self.limits.latest()
    }

    async fn status(&self) -> ProviderStatus {
        if self.secret.is_none() {
            return ProviderStatus::Unavailable {
                reason: "API key missing".into(),
            };
        }
        let mut url = join(&self.base_url, "models");
        url.query_pairs_mut().append_pair("limit", "1");
        http::probe(
            &self.name,
            &self.base_url,
            self.authorize(self.client.get(url)),
        )
        .await
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.require_key()?;
        let mut models = Vec::new();
        let mut after: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let mut url = join(&self.base_url, "models");
            {
                let mut query = url.query_pairs_mut();
                query.append_pair("limit", &PAGE_SIZE.to_string());
                if let Some(cursor) = &after {
                    query.append_pair("after_id", cursor);
                }
            }
            let request = self.authorize(self.client.get(url));
            let resp = send_checked(self.ctx(None), &self.base_url, request, LIST_TIMEOUT).await?;
            let page: ModelsPage = read_json(&self.name, "models", resp).await?;
            models.extend(page.data.into_iter().map(ModelInfo::from));
            match (page.has_more, page.last_id) {
                (true, Some(last)) => after = Some(last),
                _ => break,
            }
        }
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        Ok(models)
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatStream, ProviderError> {
        request.validate_structure()?;
        request.check_audio_support(&self.name, &[])?;
        check_images(&request)?;
        self.require_key()?;
        let body = json_body(&build_body(&request)?)?;
        let url = join(&self.base_url, "messages");
        let resp = retry_initial(&self.retry, || {
            let builder = self.authorize(with_json(self.client.post(url.clone()), &body));
            send_checked(
                self.ctx(Some(&request.model)),
                &self.base_url,
                builder,
                self.first_chunk_timeout,
            )
        })
        .await?;
        Ok(sse_chat_stream(
            &self.name,
            resp.bytes_stream().boxed(),
            self.first_chunk_timeout,
            self.idle_timeout,
            EventHandler::new(&self.name),
        ))
    }
}

#[derive(Serialize)]
struct MessagesBody<'a> {
    model: &'a str,
    max_tokens: u32,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    system: Option<String>,
    messages: Vec<ApiMessage<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<ApiTool<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    output_config: Option<OutputConfig<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<Thinking>,
}

/// Asks for readable summaries of the reasoning; by default the API leaves
/// the text out. The price is the same.
#[derive(Serialize)]
struct Thinking {
    #[serde(rename = "type")]
    kind: &'static str,
    display: &'static str,
}

/// `{name, description, input_schema}`.
#[derive(Serialize)]
struct ApiTool<'a> {
    name: &'a str,
    description: &'a str,
    input_schema: &'a serde_json::Value,
}

/// `{"format": {"type": "json_schema", "schema": ...}}`: JSON outputs.
#[derive(Serialize)]
struct OutputConfig<'a> {
    format: OutputFormat<'a>,
}

#[derive(Serialize)]
struct OutputFormat<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    schema: &'a serde_json::Value,
}

#[derive(Serialize)]
struct ApiMessage<'a> {
    role: &'static str,
    content: ApiContent<'a>,
}

/// A plain string unless the message carries images; then an array of
/// content blocks (images first, as the API recommends, then the text).
#[derive(Serialize)]
#[serde(untagged)]
enum ApiContent<'a> {
    Text(&'a str),
    Blocks(Vec<Block<'a>>),
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Block<'a> {
    Text {
        text: &'a str,
    },
    Image {
        source: ImageSource<'a>,
    },
    ToolUse {
        id: Cow<'a, str>,
        name: &'a str,
        input: &'a serde_json::Map<String, serde_json::Value>,
    },
    ToolResult {
        tool_use_id: Cow<'a, str>,
        /// Left out when empty (the field is optional).
        #[serde(skip_serializing_if = "Option::is_none")]
        content: Option<&'a str>,
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        is_error: bool,
    },
}

#[derive(Serialize)]
struct ImageSource<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    media_type: &'a str,
    data: &'a str,
}

/// The image blocks of a user message followed by its text block (the API
/// rejects empty text blocks, so an empty text is left out).
fn user_blocks(m: &ChatMessage) -> Vec<Block<'_>> {
    let mut blocks: Vec<Block<'_>> = m
        .images
        .iter()
        .map(|i| Block::Image {
            source: ImageSource {
                kind: "base64",
                media_type: &i.mime_type,
                data: &i.data,
            },
        })
        .collect();
    if !m.content.is_empty() {
        blocks.push(Block::Text { text: &m.content });
    }
    blocks
}

fn content_of(m: &ChatMessage) -> ApiContent<'_> {
    if m.images.is_empty() {
        return ApiContent::Text(&m.content);
    }
    ApiContent::Blocks(user_blocks(m))
}

/// Whether the API accepts `id` as a `tool_use` id (`^[a-zA-Z0-9_-]+$`).
fn is_api_tool_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// The ids to send for the calls of one assistant message, in call order.
/// Ids from other providers may use characters this API refuses; those get
/// a stand-in `sky_call_<n>` that no other call of the message uses. The
/// results that follow the message use the same mapping, so call and result
/// still match.
fn api_tool_ids(m: &ChatMessage) -> Vec<Cow<'_, str>> {
    let mut out: Vec<Cow<'_, str>> = Vec::with_capacity(m.tool_calls.len());
    for (i, call) in m.tool_calls.iter().enumerate() {
        if is_api_tool_id(&call.id) {
            out.push(Cow::Borrowed(&call.id));
            continue;
        }
        let mut n = i + 1;
        let id = loop {
            let candidate = format!("sky_call_{n}");
            let taken = m.tool_calls.iter().any(|c| c.id == candidate)
                || out.iter().any(|o| *o == candidate);
            if !taken {
                break candidate;
            }
            n += 1;
        };
        out.push(Cow::Owned(id));
    }
    out
}

/// The id to send for the result answering `call_id`: the mapped id of the
/// matching call of `calls` (the preceding assistant message).
fn api_result_id<'a>(call_id: &'a str, calls: &[(&'a str, Cow<'a, str>)]) -> Cow<'a, str> {
    calls
        .iter()
        .find(|(original, _)| *original == call_id)
        .map_or(Cow::Borrowed(call_id), |(_, sent)| sent.clone())
}

/// An assistant turn: plain text, or its text (when not empty) followed by
/// one `tool_use` block per call, with the ids from [`api_tool_ids`].
fn assistant_content<'a>(
    m: &'a ChatMessage,
    ids: &[Cow<'a, str>],
) -> Result<ApiContent<'a>, ProviderError> {
    if m.tool_calls.is_empty() {
        return Ok(ApiContent::Text(&m.content));
    }
    let mut blocks = Vec::with_capacity(m.tool_calls.len() + 1);
    if !m.content.is_empty() {
        blocks.push(Block::Text { text: &m.content });
    }
    for (call, id) in m.tool_calls.iter().zip(ids) {
        blocks.push(Block::ToolUse {
            id: id.clone(),
            name: &call.name,
            input: object_arguments(call, PROVIDER_NAME)?,
        });
    }
    Ok(ApiContent::Blocks(blocks))
}

/// Refuses images larger than [`MAX_IMAGE_BASE64_BYTES`] before any traffic.
fn check_images(request: &ChatRequest) -> Result<(), ProviderError> {
    let too_big = request
        .messages
        .iter()
        .flat_map(|m| &m.images)
        .any(|i| i.data.len() > MAX_IMAGE_BASE64_BYTES);
    if too_big {
        return Err(ProviderError::InvalidRequest(format!(
            "Anthropic accepts images up to {} MiB (base64-encoded); attach a smaller image",
            MAX_IMAGE_BASE64_BYTES / (1024 * 1024)
        )));
    }
    Ok(())
}

/// System messages move to the top-level `system` field; the rest keep their
/// order. Tool results become `tool_result` blocks of one user message,
/// which also takes a user message that follows them directly (results
/// first, as the API requires). The temperature is clamped to the API's
/// 0..=1 range. Plain JSON output without a schema does not exist in this
/// API and is refused.
fn build_body(request: &ChatRequest) -> Result<MessagesBody<'_>, ProviderError> {
    let mut system: Vec<&str> = Vec::new();
    let mut messages: Vec<ApiMessage<'_>> = Vec::new();
    // Whether the last message holds tool results and may take more blocks.
    let mut results_open = false;
    // Original and sent id of each call of the last assistant message.
    let mut open_calls: Vec<(&str, Cow<'_, str>)> = Vec::new();
    for m in &request.messages {
        match m.role {
            // Hoisted, so it does not separate results from the next turn.
            Role::System => {
                system.push(&m.content);
                continue;
            }
            Role::Tool => {
                let block = Block::ToolResult {
                    tool_use_id: api_result_id(
                        m.tool_call_id.as_deref().unwrap_or_default(),
                        &open_calls,
                    ),
                    content: (!m.content.is_empty()).then_some(m.content.as_str()),
                    is_error: m.tool_error,
                };
                match messages.last_mut() {
                    Some(ApiMessage {
                        content: ApiContent::Blocks(blocks),
                        ..
                    }) if results_open => blocks.push(block),
                    _ => messages.push(ApiMessage {
                        role: "user",
                        content: ApiContent::Blocks(vec![block]),
                    }),
                }
                results_open = true;
                continue;
            }
            Role::User => match messages.last_mut() {
                Some(ApiMessage {
                    content: ApiContent::Blocks(blocks),
                    ..
                }) if results_open => blocks.extend(user_blocks(m)),
                _ => messages.push(ApiMessage {
                    role: "user",
                    content: content_of(m),
                }),
            },
            Role::Assistant => {
                let ids = api_tool_ids(m);
                messages.push(ApiMessage {
                    role: "assistant",
                    content: assistant_content(m, &ids)?,
                });
                open_calls = m
                    .tool_calls
                    .iter()
                    .map(|c| c.id.as_str())
                    .zip(ids)
                    .collect();
            }
        }
        results_open = false;
    }
    if messages.is_empty() {
        return Err(ProviderError::InvalidRequest(
            "at least one user message is required besides system messages".into(),
        ));
    }
    // The API refuses a temperature together with thinking.
    let think = request.think == Some(true) && request.temperature.is_none();
    Ok(MessagesBody {
        model: &request.model,
        max_tokens: request.max_tokens.unwrap_or(if think {
            DEFAULT_MAX_TOKENS_THINKING
        } else {
            DEFAULT_MAX_TOKENS
        }),
        thinking: think.then_some(Thinking {
            kind: "adaptive",
            display: "summarized",
        }),
        stream: true,
        system: (!system.is_empty()).then(|| system.join("\n\n")),
        messages,
        temperature: request.temperature.map(|t| t.min(MAX_API_TEMPERATURE)),
        tools: request
            .tools
            .iter()
            .map(|t| ApiTool {
                name: &t.name,
                description: &t.description,
                input_schema: &t.parameters,
            })
            .collect(),
        output_config: match &request.response_format {
            None => None,
            Some(ResponseFormat::Json) => {
                return Err(ProviderError::Unsupported(
                    "Anthropic only produces JSON output for a given schema; \
                     send a JSON schema response format instead"
                        .into(),
                ))
            }
            Some(ResponseFormat::JsonSchema { schema, .. }) => Some(OutputConfig {
                format: OutputFormat {
                    kind: "json_schema",
                    schema,
                },
            }),
        },
    })
}

/// Maps Messages API stream events: `message_start` carries the input token
/// count, text arrives in `content_block_delta`, `message_delta` carries the
/// stop reason and the output token count, and `message_stop` ends the
/// stream. A `tool_use` block starts with its id and name in
/// `content_block_start`, its input arrives as `input_json_delta` text, and
/// `content_block_stop` completes it into a [`ChatEvent::ToolCall`]. `ping`
/// and other block types' start and stop events are ignored.
struct EventHandler {
    provider: String,
    input_tokens: Option<u64>,
    cache_read: Option<u64>,
    cache_written: Option<u64>,
    output_tokens: Option<u64>,
    stop_reason: Option<String>,
    tool_calls: ToolCalls,
}

impl EventHandler {
    fn new(provider: &str) -> Self {
        Self {
            provider: provider.to_owned(),
            input_tokens: None,
            cache_read: None,
            cache_written: None,
            output_tokens: None,
            stop_reason: None,
            tool_calls: ToolCalls::new(provider),
        }
    }

    /// Later events repeat the counts so far; a missing one stays.
    fn count(&mut self, u: &ApiUsage) {
        self.input_tokens = u.input_tokens.or(self.input_tokens);
        self.cache_read = u.cache_read_input_tokens.or(self.cache_read);
        self.cache_written = u.cache_creation_input_tokens.or(self.cache_written);
        self.output_tokens = u.output_tokens.or(self.output_tokens);
    }

    fn usage(&self) -> Usage {
        let cached = self.cache_read.unwrap_or(0);
        let written = self.cache_written.unwrap_or(0);
        Usage {
            prompt_tokens: self
                .input_tokens
                .map(|n| n.saturating_add(cached).saturating_add(written)),
            completion_tokens: self.output_tokens,
            cached_tokens: self.cache_read,
            ..Usage::default()
        }
    }
}

impl SseHandler for EventHandler {
    fn on_event(&mut self, event: SseEvent) -> Result<Vec<ChatEvent>, ProviderError> {
        if event.data.trim().is_empty() {
            return Ok(Vec::new());
        }
        let payload: StreamEvent = serde_json::from_str(&event.data).map_err(|e| {
            http::invalid_response(&self.provider, format!("bad stream event: {e}"))
        })?;
        match payload {
            StreamEvent::MessageStart { message } => {
                if let Some(u) = message.and_then(|m| m.usage) {
                    self.count(&u);
                }
                Ok(Vec::new())
            }
            StreamEvent::ContentBlockStart {
                index,
                content_block,
            } => {
                if let Some(BlockStart {
                    kind,
                    id,
                    name,
                    input,
                }) = content_block
                {
                    if kind == "tool_use" {
                        self.tool_calls.begin(index, id, name)?;
                        // The start event normally carries an empty input;
                        // a server that sends the whole input here is
                        // taken at its word.
                        if let Some(input) =
                            input.filter(|i| i.as_object().is_none_or(|o| !o.is_empty()))
                        {
                            self.tool_calls.append(index, &input.to_string())?;
                        }
                    }
                }
                Ok(Vec::new())
            }
            StreamEvent::ContentBlockStop { index } => Ok(self
                .tool_calls
                .finish(index)?
                .map(ChatEvent::ToolCall)
                .into_iter()
                .collect()),
            StreamEvent::ContentBlockDelta {
                index,
                delta:
                    Some(Delta {
                        ref kind,
                        partial_json: Some(ref json),
                        ..
                    }),
            } if kind == "input_json_delta" => {
                if self.tool_calls.is_open(index) {
                    self.tool_calls.append(index, json)?;
                }
                Ok(Vec::new())
            }
            StreamEvent::ContentBlockDelta { delta, .. } => match delta {
                Some(Delta {
                    kind,
                    text: Some(text),
                    ..
                }) if kind == "text_delta" && !text.is_empty() => {
                    Ok(vec![ChatEvent::Delta { content: text }])
                }
                Some(Delta {
                    kind,
                    thinking: Some(thinking),
                    ..
                }) if kind == "thinking_delta" && !thinking.is_empty() => {
                    Ok(vec![ChatEvent::Reasoning { content: thinking }])
                }
                _ => Ok(Vec::new()),
            },
            StreamEvent::MessageDelta { delta, usage } => {
                if let Some(reason) = delta.and_then(|d| d.stop_reason) {
                    self.stop_reason = Some(reason);
                }
                if let Some(u) = usage {
                    self.count(&u);
                }
                Ok(Vec::new())
            }
            StreamEvent::MessageStop => {
                // Blocks are always stopped before the message; a call left
                // open by a non-conforming server is still delivered.
                let mut events: Vec<ChatEvent> = self
                    .tool_calls
                    .finish_all()?
                    .into_iter()
                    .map(ChatEvent::ToolCall)
                    .collect();
                events.push(ChatEvent::Done {
                    finish_reason: self.stop_reason.take(),
                    usage: Some(self.usage()),
                });
                Ok(events)
            }
            StreamEvent::Error { error } => Err(stream_error(&self.provider, error)),
            StreamEvent::Other => Ok(Vec::new()),
        }
    }

    fn on_end(&mut self) -> Result<Vec<ChatEvent>, ProviderError> {
        // `message_stop` is mandatory; anything else is a truncated stream.
        Ok(Vec::new())
    }
}

fn stream_error(provider: &str, error: Option<ApiError>) -> ProviderError {
    let (kind, message) = error.map_or((String::new(), String::new()), |e| {
        (e.kind.unwrap_or_default(), e.message.unwrap_or_default())
    });
    let message: String = if message.is_empty() {
        kind.clone()
    } else {
        message
    }
    .chars()
    .take(300)
    .collect();
    let provider = provider.to_owned();
    match kind.as_str() {
        "authentication_error" | "permission_error" => ProviderError::Auth { provider, message },
        "rate_limit_error" => ProviderError::RateLimited {
            provider,
            message,
            retry_after: None,
        },
        _ => ProviderError::Upstream {
            provider,
            message: if kind.is_empty() {
                message
            } else {
                format!("{kind}: {message}")
            },
        },
    }
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum StreamEvent {
    MessageStart {
        message: Option<StartMessage>,
    },
    ContentBlockStart {
        #[serde(default)]
        index: u64,
        content_block: Option<BlockStart>,
    },
    ContentBlockDelta {
        #[serde(default)]
        index: u64,
        delta: Option<Delta>,
    },
    ContentBlockStop {
        #[serde(default)]
        index: u64,
    },
    MessageDelta {
        delta: Option<MessageDeltaBody>,
        usage: Option<ApiUsage>,
    },
    MessageStop,
    Error {
        error: Option<ApiError>,
    },
    /// `ping` and event types added in the future.
    #[serde(other)]
    Other,
}

#[derive(Deserialize)]
struct StartMessage {
    usage: Option<ApiUsage>,
}

#[derive(Deserialize)]
struct Delta {
    #[serde(rename = "type", default)]
    kind: String,
    text: Option<String>,
    /// Reasoning text of a `thinking_delta`.
    thinking: Option<String>,
    /// Input text of an `input_json_delta`.
    partial_json: Option<String>,
}

/// The `content_block` of `content_block_start`; only `tool_use` blocks
/// are read.
#[derive(Deserialize)]
struct BlockStart {
    #[serde(rename = "type", default)]
    kind: String,
    id: Option<String>,
    name: Option<String>,
    input: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct MessageDeltaBody {
    stop_reason: Option<String>,
}

#[derive(Deserialize)]
struct ApiUsage {
    /// Without the tokens read from or written to the prompt cache.
    input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct ApiError {
    #[serde(rename = "type")]
    kind: Option<String>,
    message: Option<String>,
}

#[derive(Deserialize)]
struct ModelsPage {
    #[serde(default)]
    data: Vec<ApiModel>,
    #[serde(default)]
    has_more: bool,
    last_id: Option<String>,
}

#[derive(Deserialize)]
struct ApiModel {
    id: String,
    display_name: Option<String>,
    max_input_tokens: Option<u64>,
    max_tokens: Option<u64>,
    capabilities: Option<ApiCapabilities>,
}

#[derive(Deserialize, Default)]
struct ThinkingSupport {
    supported: Option<bool>,
    types: Option<ThinkingTypes>,
}

#[derive(Deserialize)]
struct ThinkingTypes {
    adaptive: Option<Supported>,
}

#[derive(Deserialize, Default)]
struct ApiCapabilities {
    image_input: Option<Supported>,
    structured_outputs: Option<Supported>,
    thinking: Option<ThinkingSupport>,
}

#[derive(Deserialize)]
struct Supported {
    supported: Option<bool>,
}

impl From<ApiModel> for ModelInfo {
    fn from(m: ApiModel) -> Self {
        let caps = m.capabilities.unwrap_or_default();
        let flag = |s: Option<Supported>| s.and_then(|s| s.supported);
        let limit = |n: Option<u64>| n.and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0);
        let display_name = m
            .display_name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| m.id.clone());
        ModelInfo {
            id: m.id,
            display_name,
            size_bytes: None,
            family: None,
            parameter_size: None,
            quantization: None,
            capabilities: ModelCapabilities {
                vision: flag(caps.image_input),
                structured_output: flag(caps.structured_outputs),
                // Sky asks for reasoning in its adaptive form only.
                reasoning: caps.thinking.and_then(|t| match t.types {
                    Some(types) => flag(types.adaptive),
                    None => t.supported,
                }),
                context_window: limit(m.max_input_tokens),
                max_output_tokens: limit(m.max_tokens),
                ..ModelCapabilities::default()
            },
            architecture: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ChatMessage;

    fn request(messages: Vec<ChatMessage>) -> ChatRequest {
        ChatRequest {
            model: "m".into(),
            messages,
            temperature: None,
            max_tokens: None,
            think: None,
            ..ChatRequest::default()
        }
    }

    fn feed(h: &mut EventHandler, data: &str) -> Result<Vec<ChatEvent>, ProviderError> {
        h.on_event(SseEvent {
            data: data.into(),
            ..SseEvent::default()
        })
    }

    #[test]
    fn system_messages_move_to_the_system_field() {
        let r = request(vec![
            ChatMessage::new(Role::System, "Be brief."),
            ChatMessage::new(Role::User, "Hi"),
            ChatMessage::new(Role::System, "Use English."),
            ChatMessage::new(Role::Assistant, "Hello"),
            ChatMessage::new(Role::User, "Bye"),
        ]);
        let json = serde_json::to_value(build_body(&r).unwrap()).unwrap();
        assert_eq!(json["system"], "Be brief.\n\nUse English.");
        assert_eq!(json["max_tokens"], DEFAULT_MAX_TOKENS);
        assert_eq!(json["stream"], true);
        let roles: Vec<_> = json["messages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m["role"].as_str().unwrap())
            .collect();
        assert_eq!(roles, ["user", "assistant", "user"]);
        assert!(json.get("temperature").is_none());
    }

    #[test]
    fn explicit_limits_are_used_and_temperature_is_clamped() {
        let mut r = request(vec![ChatMessage::new(Role::User, "Hi")]);
        r.max_tokens = Some(77);
        r.temperature = Some(1.8);
        let json = serde_json::to_value(build_body(&r).unwrap()).unwrap();
        assert_eq!(json["max_tokens"], 77);
        assert_eq!(json["temperature"], 1.0);
        assert!(json.get("system").is_none());
    }

    #[test]
    fn requests_without_user_or_assistant_messages_are_rejected() {
        let r = request(vec![ChatMessage::new(Role::System, "x")]);
        assert_eq!(build_body(&r).err().unwrap().code(), "invalidRequest");
    }

    #[test]
    fn handler_follows_the_documented_event_flow() {
        let mut h = EventHandler::new("A");
        assert!(feed(&mut h, r#"{"type":"message_start","message":{"id":"m","usage":{"input_tokens":25,"output_tokens":1}}}"#).unwrap().is_empty());
        assert!(feed(
            &mut h,
            r#"{"type":"content_block_start","index":0,"content_block":{"type":"text","text":""}}"#
        )
        .unwrap()
        .is_empty());
        assert!(feed(&mut h, r#"{"type":"ping"}"#).unwrap().is_empty());
        assert_eq!(
            feed(&mut h, r#"{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}"#).unwrap(),
            vec![ChatEvent::Delta { content: "Hello".into() }]
        );
        // Thinking deltas become reasoning events; signatures and empty
        // (omitted) thinking are ignored.
        assert_eq!(
            feed(&mut h, r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"hm"}}"#).unwrap(),
            vec![ChatEvent::Reasoning { content: "hm".into() }]
        );
        assert!(feed(&mut h, r#"{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":""}}"#).unwrap().is_empty());
        assert!(feed(&mut h, r#"{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"abc"}}"#).unwrap().is_empty());
        assert!(feed(&mut h, r#"{"type":"content_block_stop","index":0}"#)
            .unwrap()
            .is_empty());
        assert!(feed(&mut h, r#"{"type":"message_delta","delta":{"stop_reason":"end_turn","stop_sequence":null},"usage":{"output_tokens":15}}"#).unwrap().is_empty());
        assert!(feed(&mut h, r#"{"type":"some_future_event","x":1}"#)
            .unwrap()
            .is_empty());
        assert_eq!(
            feed(&mut h, r#"{"type":"message_stop"}"#).unwrap(),
            vec![ChatEvent::Done {
                finish_reason: Some("end_turn".into()),
                usage: Some(Usage {
                    prompt_tokens: Some(25),
                    completion_tokens: Some(15),
                    ..Usage::default()
                })
            }]
        );
    }

    #[test]
    fn handler_maps_error_events() {
        let mut h = EventHandler::new("A");
        let overloaded = feed(
            &mut h,
            r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#,
        )
        .unwrap_err();
        assert_eq!(overloaded.code(), "upstream");
        assert!(overloaded.to_string().contains("Overloaded"));
        let auth = feed(
            &mut h,
            r#"{"type":"error","error":{"type":"authentication_error","message":"bad"}}"#,
        )
        .unwrap_err();
        assert_eq!(auth.code(), "auth");
        let limited = feed(
            &mut h,
            r#"{"type":"error","error":{"type":"rate_limit_error","message":"slow"}}"#,
        )
        .unwrap_err();
        assert_eq!(limited.code(), "rateLimited");
    }

    #[test]
    fn model_capabilities_come_from_the_api_fields() {
        let m: ApiModel = serde_json::from_str(
            r#"{"type":"model","id":"claude-x","display_name":"Claude X",
                "max_input_tokens":200000,"max_tokens":64000,
                "capabilities":{"image_input":{"supported":true},
                  "structured_outputs":{"supported":false},
                  "thinking":{"supported":true,"types":{"adaptive":{"supported":true}}}}}"#,
        )
        .unwrap();
        let info = ModelInfo::from(m);
        assert_eq!(info.display_name, "Claude X");
        let c = info.capabilities;
        assert_eq!(c.vision, Some(true));
        assert_eq!(c.structured_output, Some(false));
        assert_eq!(c.reasoning, Some(true));
        assert_eq!(c.tool_calling, None);
        assert_eq!(c.context_window, Some(200_000));
        assert_eq!(c.max_output_tokens, Some(64_000));
    }

    #[test]
    fn cached_tokens_count_towards_the_prompt() {
        let mut h = EventHandler::new("A");
        feed(
            &mut h,
            r#"{"type":"message_start","message":{"usage":{"input_tokens":50,"cache_read_input_tokens":200000,"cache_creation_input_tokens":10,"output_tokens":1}}}"#,
        )
        .unwrap();
        feed(
            &mut h,
            r#"{"type":"message_delta","delta":{},"usage":{"output_tokens":9}}"#,
        )
        .unwrap();
        let usage = h.usage();
        assert_eq!(usage.prompt_tokens, Some(200_060));
        assert_eq!(usage.cached_tokens, Some(200_000));
        assert_eq!(usage.completion_tokens, Some(9));
    }

    #[test]
    fn thinking_is_requested_in_readable_form_only_when_wanted() {
        let mut r = request(vec![ChatMessage::new(Role::User, "hi")]);
        let body = serde_json::to_value(build_body(&r).unwrap()).unwrap();
        assert!(body.get("thinking").is_none());
        assert_eq!(body["max_tokens"], DEFAULT_MAX_TOKENS);
        r.think = Some(true);
        let body = serde_json::to_value(build_body(&r).unwrap()).unwrap();
        assert_eq!(body["thinking"]["type"], "adaptive");
        assert_eq!(body["thinking"]["display"], "summarized");
        assert_eq!(body["max_tokens"], DEFAULT_MAX_TOKENS_THINKING);
        r.temperature = Some(0.5);
        let body = serde_json::to_value(build_body(&r).unwrap()).unwrap();
        assert!(body.get("thinking").is_none());
    }

    #[test]
    fn models_without_capability_data_are_unknown() {
        let m: ApiModel =
            serde_json::from_str(r#"{"id":"claude-old","capabilities":null,"max_tokens":0}"#)
                .unwrap();
        let info = ModelInfo::from(m);
        assert_eq!(info.display_name, "claude-old");
        assert_eq!(info.capabilities, ModelCapabilities::default());
    }

    #[test]
    fn plain_http_is_refused_for_remote_hosts() {
        assert!(AnthropicProvider::new("http://api.example.com/v1", None).is_err());
        assert!(AnthropicProvider::new("http://127.0.0.1:9/v1", None).is_ok());
    }
}
