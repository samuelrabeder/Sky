//! Provider for servers that speak the OpenAI Chat Completions protocol
//! (OpenAI, OpenRouter, DeepSeek, Mistral, LM Studio, llama.cpp server and
//! custom endpoints).

use std::borrow::Cow;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::stream::StreamExt;
use reqwest::header::AUTHORIZATION;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::http::{
    self, build_client, join, json_body, parse_base_url, read_json, send_checked, with_json,
    ErrorContext, Secret, DEFAULT_FIRST_CHUNK_TIMEOUT, DEFAULT_IDLE_TIMEOUT, LIST_TIMEOUT,
};
use crate::retry::{retry_initial, RetryPolicy};
use crate::sse::SseEvent;
use crate::sse_stream::{sse_chat_stream, SseHandler};
use crate::tool_stream::ToolCalls;
use crate::types::{merge_system_runs, refuse_cloud_name, OutgoingMessage};
use crate::{
    is_cloud_model_name, AudioAttachment, ChatEvent, ChatRequest, ChatStream, ModelCapabilities,
    ModelInfo, Provider, ProviderError, ProviderInfo, ProviderKind, ProviderStatus, ResponseFormat,
    Role, ToolDefinition, Usage,
};

/// Audio types the protocol's `input_audio` part documents, with the
/// `format` value each is sent as.
const AUDIO_FORMATS: [(&str, &str); 2] = [("audio/wav", "wav"), ("audio/mpeg", "mp3")];

/// Settings of one OpenAI-compatible provider instance.
#[derive(Clone)]
pub struct OpenAiCompatConfig {
    /// Stable identifier, see [`ProviderInfo::id`].
    pub id: String,
    /// Display name; also used in error messages.
    pub name: String,
    pub kind: ProviderKind,
    /// API root including the version prefix, e.g. `https://api.openai.com/v1`.
    pub base_url: String,
    /// Bearer token. Optional for local servers.
    pub api_key: Option<String>,
    /// When set, using the provider without a key fails with an `auth` error
    /// instead of sending an unauthenticated request.
    pub requires_api_key: bool,
    /// Accept plain `http` only for loopback hosts.
    pub https_unless_loopback: bool,
}

impl fmt::Debug for OpenAiCompatConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatConfig")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("requires_api_key", &self.requires_api_key)
            .field("has_api_key", &self.api_key.is_some())
            .finish_non_exhaustive()
    }
}

pub struct OpenAiCompatProvider {
    id: String,
    name: String,
    kind: ProviderKind,
    client: reqwest::Client,
    base_url: Url,
    secret: Option<Secret>,
    requires_key: bool,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
    retry: RetryPolicy,
}

impl fmt::Debug for OpenAiCompatProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAiCompatProvider")
            .field("id", &self.id)
            .field("endpoint", &self.base_url.as_str())
            .field("has_api_key", &self.secret.is_some())
            .finish_non_exhaustive()
    }
}

impl OpenAiCompatProvider {
    pub fn new(config: OpenAiCompatConfig) -> Result<Self, ProviderError> {
        let base_url =
            parse_base_url(&config.base_url, &config.name, config.https_unless_loopback)?;
        let client = build_client(&base_url)?;
        let secret = config
            .api_key
            .as_deref()
            .filter(|k| !k.trim().is_empty())
            .map(Secret::parse)
            .transpose()?;
        Ok(Self {
            id: config.id,
            name: config.name,
            kind: config.kind,
            client,
            base_url,
            secret,
            requires_key: config.requires_api_key,
            first_chunk_timeout: DEFAULT_FIRST_CHUNK_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            retry: RetryPolicy::default(),
        })
    }

    /// Overrides how long a chat may wait for its first response data and,
    /// afterwards, for each following chunk.
    #[must_use]
    pub fn with_stream_timeouts(mut self, first_chunk: Duration, idle: Duration) -> Self {
        self.first_chunk_timeout = first_chunk;
        self.idle_timeout = idle;
        self
    }

    /// Overrides the retry policy of the initial chat request.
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
        }
    }

    fn authorize(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.secret {
            Some(secret) => request.header(AUTHORIZATION, secret.bearer_value()),
            None => request,
        }
    }

    fn require_key(&self) -> Result<(), ProviderError> {
        if self.requires_key && self.secret.is_none() {
            return Err(ProviderError::Auth {
                provider: self.name.clone(),
                message: "API key missing".into(),
            });
        }
        Ok(())
    }

    async fn open_chat(
        &self,
        request: &ChatRequest,
        include_usage: bool,
    ) -> Result<reqwest::Response, ProviderError> {
        let body = ChatBody {
            model: &request.model,
            messages: merge_system_runs(&request.messages)
                .into_iter()
                .map(ApiMessage::from)
                .collect(),
            stream: true,
            stream_options: include_usage.then_some(StreamOptions {
                include_usage: true,
            }),
            temperature: request.temperature,
            max_tokens: request.max_tokens,
            tools: request.tools.iter().map(ApiTool::from).collect(),
            response_format: request
                .response_format
                .as_ref()
                .map(ApiResponseFormat::from),
        };
        let url = join(&self.base_url, "chat/completions");
        let body = json_body(&body)?;
        retry_initial(&self.retry, || {
            let builder = self.authorize(with_json(self.client.post(url.clone()), &body));
            send_checked(
                self.ctx(Some(&request.model)),
                &self.base_url,
                builder,
                self.first_chunk_timeout,
            )
        })
        .await
    }
}

#[async_trait]
impl Provider for OpenAiCompatProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind,
            endpoint: self.base_url.to_string(),
        }
    }

    async fn status(&self) -> ProviderStatus {
        if self.requires_key && self.secret.is_none() {
            return ProviderStatus::Unavailable {
                reason: "API key missing".into(),
            };
        }
        let request = self.authorize(self.client.get(join(&self.base_url, "models")));
        http::probe(&self.name, &self.base_url, request).await
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        self.require_key()?;
        let request = self.authorize(self.client.get(join(&self.base_url, "models")));
        let resp = send_checked(self.ctx(None), &self.base_url, request, LIST_TIMEOUT).await?;
        let body: ModelsBody = read_json(&self.name, "models", resp).await?;
        let mut models: Vec<ModelInfo> = body
            .data
            .into_iter()
            .filter_map(|v| serde_json::from_value::<ModelEntry>(v).ok())
            .filter(ModelEntry::produces_text)
            .map(Into::into)
            // Ollama's `/v1` API lists the models it forwards to its cloud.
            .filter(|m: &ModelInfo| self.kind != ProviderKind::Local || !is_cloud_model_name(&m.id))
            .collect();
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        Ok(models)
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatStream, ProviderError> {
        request.validate_structure()?;
        let supported: Vec<&str> = AUDIO_FORMATS.iter().map(|(mime, _)| *mime).collect();
        request.check_audio_support(&self.name, &supported)?;
        self.require_key()?;
        if self.kind == ProviderKind::Local {
            refuse_cloud_name(&request.model)?;
        }
        let resp = match self.open_chat(&request, true).await {
            // Some servers reject `stream_options`; ask again without it
            // (usage is then simply not reported).
            Err(ProviderError::Http {
                status: 400,
                message,
                ..
            }) if message.to_lowercase().contains("stream_options") => {
                self.open_chat(&request, false).await?
            }
            other => other?,
        };
        Ok(sse_chat_stream(
            &self.name,
            resp.bytes_stream().boxed(),
            self.first_chunk_timeout,
            self.idle_timeout,
            ChunkHandler::new(&self.name),
        ))
    }
}

#[derive(Serialize)]
struct ChatBody<'a> {
    model: &'a str,
    messages: Vec<ApiMessage<'a>>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream_options: Option<StreamOptions>,
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_tokens: Option<u32>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<ApiTool<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ApiResponseFormat<'a>>,
}

/// `{"type": "function", "function": {name, description, parameters}}`.
#[derive(Serialize)]
struct ApiTool<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    function: ApiFunction<'a>,
}

#[derive(Serialize)]
struct ApiFunction<'a> {
    name: &'a str,
    description: &'a str,
    parameters: &'a serde_json::Value,
}

impl<'a> From<&'a ToolDefinition> for ApiTool<'a> {
    fn from(t: &'a ToolDefinition) -> Self {
        Self {
            kind: "function",
            function: ApiFunction {
                name: &t.name,
                description: &t.description,
                parameters: &t.parameters,
            },
        }
    }
}

/// `{"type": "json_object"}` or `{"type": "json_schema", "json_schema":
/// {name, schema, strict?}}`.
#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ApiResponseFormat<'a> {
    JsonObject,
    JsonSchema { json_schema: ApiJsonSchema<'a> },
}

#[derive(Serialize)]
struct ApiJsonSchema<'a> {
    name: &'a str,
    schema: &'a serde_json::Value,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    strict: bool,
}

impl<'a> From<&'a ResponseFormat> for ApiResponseFormat<'a> {
    fn from(f: &'a ResponseFormat) -> Self {
        match f {
            ResponseFormat::Json => Self::JsonObject,
            ResponseFormat::JsonSchema {
                name,
                schema,
                strict,
            } => Self::JsonSchema {
                json_schema: ApiJsonSchema {
                    name,
                    schema,
                    strict: *strict,
                },
            },
        }
    }
}

/// One message. `content` is `null` only for an assistant turn that
/// consists of tool calls alone (the protocol allows that); `tool_calls`
/// and `tool_call_id` appear only on the roles that carry them.
#[derive(Serialize)]
struct ApiMessage<'a> {
    role: Role,
    content: Option<ApiContent<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tool_calls: Vec<ApiToolCall<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_call_id: Option<&'a str>,
}

#[derive(Serialize)]
struct ApiToolCall<'a> {
    id: &'a str,
    #[serde(rename = "type")]
    kind: &'static str,
    function: ApiCallFunction<'a>,
}

/// The protocol carries arguments as JSON text.
#[derive(Serialize)]
struct ApiCallFunction<'a> {
    name: &'a str,
    arguments: Cow<'a, str>,
}

/// A plain string unless the message carries images; then the content-parts
/// array (a text part, left out when the text is empty, followed by one
/// `image_url` part per image).
#[derive(Serialize)]
#[serde(untagged)]
enum ApiContent<'a> {
    Text(Cow<'a, str>),
    Parts(Vec<ApiPart<'a>>),
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ApiPart<'a> {
    Text { text: Cow<'a, str> },
    ImageUrl { image_url: ImageUrl },
    InputAudio { input_audio: InputAudio<'a> },
}

#[derive(Serialize)]
struct InputAudio<'a> {
    data: &'a str,
    format: &'static str,
}

/// The `format` value of an audio clip; `chat` refused other types before.
fn audio_format(a: &AudioAttachment) -> &'static str {
    AUDIO_FORMATS
        .iter()
        .find(|(mime, _)| *mime == a.mime_type)
        .map_or("wav", |(_, format)| format)
}

#[derive(Serialize)]
struct ImageUrl {
    /// `data:<mime>;base64,<data>`. The protocol wants one string, so this
    /// is the one place the image data is copied (once per request; the
    /// serialized body is then reused for retries).
    url: String,
}

impl<'a> From<OutgoingMessage<'a>> for ApiMessage<'a> {
    fn from(m: OutgoingMessage<'a>) -> Self {
        let audio = &m.source.audio;
        let tool_calls: Vec<ApiToolCall<'a>> = m
            .source
            .tool_calls
            .iter()
            .map(|c| ApiToolCall {
                id: &c.id,
                kind: "function",
                function: ApiCallFunction {
                    name: &c.name,
                    arguments: match &c.arguments {
                        // Unparsed text the model produced goes back as is.
                        serde_json::Value::String(raw) => Cow::Borrowed(raw.as_str()),
                        other => Cow::Owned(other.to_string()),
                    },
                },
            })
            .collect();
        let content = if m.images.is_empty() && audio.is_empty() {
            (!(m.content.is_empty() && !tool_calls.is_empty()))
                .then_some(ApiContent::Text(m.content))
        } else {
            let mut parts = Vec::with_capacity(m.images.len() + audio.len() + 1);
            // Some servers reject empty text parts.
            if !m.content.is_empty() {
                parts.push(ApiPart::Text { text: m.content });
            }
            parts.extend(m.images.iter().map(|i| ApiPart::ImageUrl {
                image_url: ImageUrl {
                    url: format!("data:{};base64,{}", i.mime_type, i.data),
                },
            }));
            parts.extend(audio.iter().map(|a| ApiPart::InputAudio {
                input_audio: InputAudio {
                    data: &a.data,
                    format: audio_format(a),
                },
            }));
            Some(ApiContent::Parts(parts))
        };
        Self {
            role: m.role,
            content,
            tool_calls,
            tool_call_id: m.source.tool_call_id.as_deref(),
        }
    }
}

#[derive(Serialize)]
struct StreamOptions {
    include_usage: bool,
}

/// Interprets the `data:` payloads of a Chat Completions stream. The finish
/// reason and the usage arrive in separate chunks, so `Done` is produced at
/// the `[DONE]` sentinel (or at the end of the body if a server omits it
/// after a finish reason).
///
/// Tool calls arrive as `delta.tool_calls` fragments keyed by `index`: the
/// first fragment of a call carries its id and name, the following ones
/// pieces of the argument text. Every call is emitted as one
/// [`ChatEvent::ToolCall`] once the choice finishes (or at the end of the
/// stream), always before `Done`.
struct ChunkHandler {
    provider: String,
    finish_reason: Option<String>,
    usage: Option<Usage>,
    tool_calls: ToolCalls,
}

impl ChunkHandler {
    fn new(provider: &str) -> Self {
        Self {
            provider: provider.to_owned(),
            finish_reason: None,
            usage: None,
            tool_calls: ToolCalls::new(provider),
        }
    }

    /// Emits the calls whose arguments are complete.
    fn flush_tool_calls(&mut self, events: &mut Vec<ChatEvent>) -> Result<(), ProviderError> {
        events.extend(
            self.tool_calls
                .finish_all()?
                .into_iter()
                .map(ChatEvent::ToolCall),
        );
        Ok(())
    }

    fn done(&mut self) -> Result<Vec<ChatEvent>, ProviderError> {
        let mut events = Vec::new();
        self.flush_tool_calls(&mut events)?;
        events.push(ChatEvent::Done {
            finish_reason: self.finish_reason.take(),
            usage: self.usage.take(),
        });
        Ok(events)
    }

    fn on_tool_delta(&mut self, delta: ToolCallDelta) -> Result<(), ProviderError> {
        let key = match delta.index {
            Some(i) => i,
            // Servers that leave out `index` send one call at a time: a new
            // id starts the next call, anything else continues the last.
            None => match self.tool_calls.last_open_key() {
                Some(last)
                    if delta.id.is_none()
                        || delta.id.as_deref() == self.tool_calls.open_id(last) =>
                {
                    last
                }
                Some(last) => last.checked_add(1).ok_or_else(|| {
                    http::invalid_response(&self.provider, "tool call index out of range")
                })?,
                None => 0,
            },
        };
        let function = delta.function.unwrap_or_default();
        self.tool_calls.begin(key, delta.id, function.name)?;
        if let Some(fragment) = function.arguments.filter(|a| !a.is_empty()) {
            self.tool_calls.append(key, &fragment)?;
        }
        Ok(())
    }
}

impl SseHandler for ChunkHandler {
    fn on_event(&mut self, event: SseEvent) -> Result<Vec<ChatEvent>, ProviderError> {
        let data = event.data.trim();
        if data.is_empty() {
            return Ok(Vec::new());
        }
        if data == "[DONE]" {
            return self.done();
        }
        let chunk: Chunk = serde_json::from_str(data).map_err(|e| {
            http::invalid_response(&self.provider, format!("bad stream chunk: {e}"))
        })?;
        if let Some(error) = chunk.error {
            let message = error
                .get("message")
                .and_then(|m| m.as_str())
                .or_else(|| error.as_str())
                .unwrap_or("unknown error")
                .chars()
                .take(300)
                .collect();
            return Err(ProviderError::Upstream {
                provider: self.provider.clone(),
                message,
            });
        }
        if let Some(usage) = chunk.usage {
            self.usage = Some(Usage {
                prompt_tokens: usage.prompt_tokens,
                completion_tokens: usage.completion_tokens,
                ..Usage::default()
            });
        }
        let mut events = Vec::new();
        if let Some(choice) = chunk.choices.into_iter().next() {
            let delta = choice.delta.unwrap_or_default();
            // Servers use either `reasoning_content` or `reasoning`; a chunk
            // normally carries only one of them.
            let reasoning = delta
                .reasoning_content
                .filter(|r| !r.is_empty())
                .or(delta.reasoning.filter(|r| !r.is_empty()));
            if let Some(content) = reasoning {
                events.push(ChatEvent::Reasoning { content });
            }
            let content = delta.content.unwrap_or_default();
            if !content.is_empty() {
                events.push(ChatEvent::Delta { content });
            }
            for call in delta.tool_calls.into_iter().flatten() {
                self.on_tool_delta(call)?;
            }
            if let Some(reason) = choice.finish_reason.filter(|r| !r.is_empty()) {
                self.finish_reason = Some(reason);
                self.flush_tool_calls(&mut events)?;
            }
        }
        Ok(events)
    }

    fn on_end(&mut self) -> Result<Vec<ChatEvent>, ProviderError> {
        if self.finish_reason.is_some() {
            self.done()
        } else {
            Ok(Vec::new())
        }
    }
}

#[derive(Deserialize)]
struct Chunk {
    #[serde(default)]
    choices: Vec<Choice>,
    usage: Option<ApiUsage>,
    error: Option<serde_json::Value>,
}

#[derive(Deserialize)]
struct Choice {
    delta: Option<Delta>,
    finish_reason: Option<String>,
}

#[derive(Deserialize, Default)]
struct Delta {
    content: Option<String>,
    reasoning_content: Option<String>,
    reasoning: Option<String>,
    tool_calls: Option<Vec<ToolCallDelta>>,
}

/// One fragment of a streamed tool call.
#[derive(Deserialize)]
struct ToolCallDelta {
    index: Option<u64>,
    id: Option<String>,
    function: Option<FunctionDelta>,
}

#[derive(Deserialize, Default)]
struct FunctionDelta {
    name: Option<String>,
    arguments: Option<String>,
}

#[derive(Deserialize)]
struct ApiUsage {
    prompt_tokens: Option<u64>,
    completion_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct ModelsBody {
    #[serde(default)]
    data: Vec<serde_json::Value>,
}

/// One entry of `GET /models`. Only `id` is part of the base protocol; the
/// other fields are extensions (OpenRouter publishes them) and are used for
/// capabilities when present.
#[derive(Deserialize)]
struct ModelEntry {
    id: String,
    name: Option<String>,
    context_length: Option<u64>,
    architecture: Option<Architecture>,
    supported_parameters: Option<Vec<String>>,
    top_provider: Option<TopProvider>,
}

#[derive(Deserialize)]
struct Architecture {
    input_modalities: Option<Vec<String>>,
    output_modalities: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct TopProvider {
    max_completion_tokens: Option<u64>,
}

impl ModelEntry {
    /// Models that declare their output modalities without text (image
    /// generators, for example) are not chat models.
    fn produces_text(&self) -> bool {
        match self
            .architecture
            .as_ref()
            .and_then(|a| a.output_modalities.as_ref())
        {
            Some(out) if !out.is_empty() => out.iter().any(|m| m == "text"),
            _ => true,
        }
    }
}

impl From<ModelEntry> for ModelInfo {
    fn from(m: ModelEntry) -> Self {
        let has = |list: &Option<Vec<String>>, wanted: &str| {
            list.as_ref().map(|l| l.iter().any(|v| v == wanted))
        };
        let input = m
            .architecture
            .as_ref()
            .and_then(|a| a.input_modalities.clone());
        let capabilities = ModelCapabilities {
            vision: has(&input, "image"),
            audio_input: has(&input, "audio"),
            tool_calling: has(&m.supported_parameters, "tools"),
            structured_output: has(&m.supported_parameters, "structured_outputs"),
            reasoning: has(&m.supported_parameters, "reasoning"),
            context_window: m
                .context_length
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0),
            max_output_tokens: m
                .top_provider
                .and_then(|t| t.max_completion_tokens)
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0),
            ..ModelCapabilities::default()
        };
        let display_name = m
            .name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| m.id.clone());
        ModelInfo {
            id: m.id,
            display_name,
            size_bytes: None,
            family: None,
            parameter_size: None,
            quantization: None,
            capabilities,
            architecture: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(data: &str) -> SseEvent {
        SseEvent {
            data: data.into(),
            ..SseEvent::default()
        }
    }

    #[test]
    fn debug_output_hides_the_key() {
        let p = OpenAiCompatProvider::new(OpenAiCompatConfig {
            id: "x".into(),
            name: "X".into(),
            kind: ProviderKind::Remote,
            base_url: "https://example.com/v1".into(),
            api_key: Some("sk-top-secret".into()),
            requires_api_key: true,
            https_unless_loopback: true,
        })
        .unwrap();
        let text = format!("{p:?} {:?}", p.info());
        assert!(!text.contains("top-secret"), "{text}");
    }

    #[test]
    fn handler_maps_content_finish_usage_and_done() {
        let mut h = ChunkHandler::new("X");
        // Role-only first chunk produces nothing.
        assert!(h
            .on_event(event(
                r#"{"choices":[{"index":0,"delta":{"role":"assistant","content":""}}]}"#
            ))
            .unwrap()
            .is_empty());
        let events = h
            .on_event(event(r#"{"choices":[{"delta":{"content":"Hi"}}]}"#))
            .unwrap();
        assert_eq!(
            events,
            vec![ChatEvent::Delta {
                content: "Hi".into()
            }]
        );
        // Reasoning-only deltas yield reasoning, never a delta.
        assert_eq!(
            h.on_event(event(
                r#"{"choices":[{"delta":{"reasoning_content":"hmm","content":null}}]}"#
            ))
            .unwrap(),
            vec![ChatEvent::Reasoning {
                content: "hmm".into()
            }]
        );
        assert_eq!(
            h.on_event(event(r#"{"choices":[{"delta":{"reasoning":"ok"}}]}"#))
                .unwrap(),
            vec![ChatEvent::Reasoning {
                content: "ok".into()
            }]
        );
        assert!(h
            .on_event(event(
                r#"{"choices":[{"delta":{},"finish_reason":"stop"}]}"#
            ))
            .unwrap()
            .is_empty());
        assert!(h
            .on_event(event(
                r#"{"choices":[],"usage":{"prompt_tokens":4,"completion_tokens":2,"total_tokens":6}}"#
            ))
            .unwrap()
            .is_empty());
        let done = h.on_event(event("[DONE]")).unwrap();
        assert_eq!(
            done,
            vec![ChatEvent::Done {
                finish_reason: Some("stop".into()),
                usage: Some(Usage {
                    prompt_tokens: Some(4),
                    completion_tokens: Some(2),
                    ..Usage::default()
                })
            }]
        );
    }

    #[test]
    fn handler_reports_stream_errors_and_bad_json() {
        let mut h = ChunkHandler::new("X");
        let err = h
            .on_event(event(r#"{"error":{"message":"overloaded","code":529}}"#))
            .unwrap_err();
        assert_eq!(err.code(), "upstream");
        assert!(err.to_string().contains("overloaded"));
        assert_eq!(
            h.on_event(event("{oops")).unwrap_err().code(),
            "invalidResponse"
        );
    }

    #[test]
    fn tool_call_index_at_the_top_of_the_range_does_not_overflow() {
        let mut h = ChunkHandler::new("X");
        h.on_event(event(&format!(
            r#"{{"choices":[{{"delta":{{"tool_calls":[{{"index":{},"id":"a","function":{{"name":"f"}}}}]}}}}]}}"#,
            u64::MAX
        )))
        .unwrap();
        // No index and a new id: the next call would get index MAX + 1.
        let err = h
            .on_event(event(
                r#"{"choices":[{"delta":{"tool_calls":[{"id":"b","function":{"name":"g"}}]}}]}"#,
            ))
            .unwrap_err();
        assert_eq!(err.code(), "invalidResponse");
    }

    #[test]
    fn end_without_done_is_ok_only_after_a_finish_reason() {
        let mut h = ChunkHandler::new("X");
        assert!(h.on_end().unwrap().is_empty());
        h.on_event(event(
            r#"{"choices":[{"delta":{},"finish_reason":"length"}]}"#,
        ))
        .unwrap();
        assert!(matches!(
            h.on_end().unwrap().as_slice(),
            [ChatEvent::Done { finish_reason: Some(r), usage: None }] if r == "length"
        ));
    }

    #[test]
    fn plain_model_entries_have_unknown_capabilities() {
        let entry: ModelEntry = serde_json::from_str(r#"{"id":"m","object":"model"}"#).unwrap();
        let info = ModelInfo::from(entry);
        assert_eq!(info.display_name, "m");
        assert_eq!(info.capabilities, ModelCapabilities::default());
    }

    #[test]
    fn extended_model_entries_fill_capabilities() {
        let entry: ModelEntry = serde_json::from_str(
            r#"{"id":"a/b","name":"A: B","context_length":128000,
                "architecture":{"input_modalities":["text","image"],"output_modalities":["text"]},
                "supported_parameters":["tools","temperature"],
                "top_provider":{"max_completion_tokens":16384}}"#,
        )
        .unwrap();
        assert!(entry.produces_text());
        let c = ModelInfo::from(entry).capabilities;
        assert_eq!(c.vision, Some(true));
        assert_eq!(c.audio_input, Some(false));
        assert_eq!(c.tool_calling, Some(true));
        assert_eq!(c.structured_output, Some(false));
        assert_eq!(c.reasoning, Some(false));
        assert_eq!(c.context_window, Some(128_000));
        assert_eq!(c.max_output_tokens, Some(16_384));
    }

    #[test]
    fn image_only_output_models_are_not_chat_models() {
        let entry: ModelEntry =
            serde_json::from_str(r#"{"id":"img","architecture":{"output_modalities":["image"]}}"#)
                .unwrap();
        assert!(!entry.produces_text());
    }
}
