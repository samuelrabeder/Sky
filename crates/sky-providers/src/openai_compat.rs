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
    STATUS_TIMEOUT,
};
use crate::limits::LimitStore;
use crate::responses;
use crate::retry::{retry_initial, RetryPolicy};
use crate::sse::SseEvent;
use crate::sse_stream::{sse_chat_stream, SseHandler};
use crate::tool_stream::ToolCalls;
use crate::types::{merge_system_runs, refuse_cloud_name, OutgoingMessage};
use crate::{
    is_cloud_model_name, AccountBalance, AudioAttachment, ChatEvent, ChatRequest, ChatStream,
    ModelCapabilities, ModelInfo, Provider, ProviderError, ProviderInfo, ProviderKind,
    ProviderStatus, RateLimits, ResponseFormat, Role, ToolDefinition, Usage,
};

/// Audio types the protocol's `input_audio` part documents, with the
/// `format` value each is sent as.
const AUDIO_FORMATS: [(&str, &str); 2] = [("audio/wav", "wav"), ("audio/mpeg", "mp3")];

/// Where a server departs from the common protocol or documents more than it.
/// Chosen by the preset, never guessed from the address.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Dialect {
    #[default]
    Generic,
    /// Chats over the Responses API ([`crate::responses`]): the newest
    /// models refuse tools together with reasoning on `chat/completions`.
    OpenAi,
    /// Reports spending under `key`.
    OpenRouter,
    /// Reports credit under `/user/balance`. With tools it wants the
    /// reasoning of every earlier assistant turn back and refuses the
    /// request (HTTP 400) when one is missing.
    DeepSeek,
    Mistral,
    /// Describes its models under `/api/v1/models`.
    LmStudio,
    /// Describes the loaded model under `/props`.
    LlamaCpp,
}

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
    pub dialect: Dialect,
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
    dialect: Dialect,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
    retry: RetryPolicy,
    limits: LimitStore,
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
            dialect: config.dialect,
            first_chunk_timeout: DEFAULT_FIRST_CHUNK_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            retry: RetryPolicy::default(),
            limits: LimitStore::default(),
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
            limits: Some(&self.limits),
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

    /// The server's root: the base URL without its version segment.
    fn root(&self, path: &str) -> Url {
        let up = if self.base_url.path().ends_with("/v1/") {
            "../"
        } else {
            ""
        };
        join(&self.base_url, &format!("{up}{path}"))
    }

    /// Extra metadata from a local server's own API. It only refines the
    /// list, so a server without it (an older version) is no error.
    async fn extra<T: serde::de::DeserializeOwned>(&self, path: &str) -> Option<T> {
        let request = self.authorize(self.client.get(self.root(path)));
        let resp = send_checked(self.ctx(None), &self.base_url, request, STATUS_TIMEOUT)
            .await
            .ok()?;
        read_json(&self.name, "model details", resp).await.ok()
    }

    async fn describe_models(&self, models: &mut Vec<ModelInfo>) {
        match self.dialect {
            Dialect::LmStudio => {
                if let Some(list) = self.extra::<LmStudioModels>("api/v1/models").await {
                    for entry in list.models {
                        entry.apply(models);
                    }
                }
            }
            // One process serves one model; in router mode the answer does
            // not say which model it describes.
            Dialect::LlamaCpp if models.len() == 1 => {
                if let Some(props) = self.extra::<LlamaProps>("props").await {
                    let c = &mut models[0].capabilities;
                    c.vision = props.modalities.vision.or(c.vision);
                    c.audio_input = props.modalities.audio.or(c.audio_input);
                    c.tool_calling = props.chat_template_caps.supports_tools;
                }
            }
            _ => {}
        }
    }

    async fn open_chat(
        &self,
        request: &ChatRequest,
        include_usage: bool,
    ) -> Result<reqwest::Response, ProviderError> {
        let mut messages: Vec<ApiMessage<'_>> = merge_system_runs(&request.messages)
            .into_iter()
            .map(ApiMessage::from)
            .collect();
        // Without tools the service ignores earlier reasoning.
        let replay = self.dialect == Dialect::DeepSeek && !request.tools.is_empty();
        let complete = messages
            .iter()
            .all(|m| m.role != Role::Assistant || m.reasoning_content.is_some());
        if !(replay && complete) {
            for m in &mut messages {
                m.reasoning_content = None;
            }
        }
        let body = ChatBody {
            model: &request.model,
            messages,
            // Better an answer without reasoning than a refused request.
            thinking: (replay && !complete).then_some(Thinking { kind: "disabled" }),
            stream: true,
            stream_options: include_usage.then_some(StreamOptions {
                include_usage: true,
            }),
            temperature: request.temperature,
            max_tokens: match self.dialect {
                Dialect::OpenRouter | Dialect::DeepSeek | Dialect::Mistral => {
                    request.output_limit()
                }
                // A local model would use the extra room to ramble.
                _ => request.max_tokens,
            },
            tools: request.tools.iter().map(ApiTool::from).collect(),
            response_format: request
                .response_format
                .as_ref()
                .map(ApiResponseFormat::from),
        };
        self.post("chat/completions", &body, &request.model).await
    }

    async fn post(
        &self,
        path: &str,
        body: &impl Serialize,
        model: &str,
    ) -> Result<reqwest::Response, ProviderError> {
        let url = join(&self.base_url, path);
        let body = json_body(body)?;
        retry_initial(&self.retry, || {
            let builder = self.authorize(with_json(self.client.post(url.clone()), &body));
            send_checked(
                self.ctx(Some(model)),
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

    fn rate_limits(&self) -> Option<RateLimits> {
        self.limits.latest()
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
            .entries()
            .into_iter()
            .filter_map(|v| serde_json::from_value::<ModelEntry>(v).ok())
            .filter(ModelEntry::chats)
            .map(Into::into)
            // Ollama's `/v1` API lists the models it forwards to its cloud.
            .filter(|m: &ModelInfo| self.kind != ProviderKind::Local || !is_cloud_model_name(&m.id))
            .collect();
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        self.describe_models(&mut models).await;
        Ok(models)
    }

    fn reports_account(&self) -> bool {
        matches!(self.dialect, Dialect::OpenRouter | Dialect::DeepSeek)
    }

    async fn account(&self) -> Result<Vec<AccountBalance>, ProviderError> {
        self.require_key()?;
        let get = |url| async {
            let request = self.authorize(self.client.get(url));
            send_checked(self.ctx(None), &self.base_url, request, LIST_TIMEOUT).await
        };
        match self.dialect {
            Dialect::OpenRouter => {
                let resp = get(join(&self.base_url, "key")).await?;
                let body: OpenRouterKey = read_json(&self.name, "account", resp).await?;
                Ok(vec![body.data.into()])
            }
            Dialect::DeepSeek => {
                let resp = get(self.root("user/balance")).await?;
                let body: DeepSeekBalance = read_json(&self.name, "account", resp).await?;
                Ok(body.balance_infos.into_iter().map(Into::into).collect())
            }
            _ => Err(ProviderError::Unsupported(
                "this provider does not report the account's credit".into(),
            )),
        }
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatStream, ProviderError> {
        request.validate_structure()?;
        let supported: Vec<&str> = AUDIO_FORMATS.iter().map(|(mime, _)| *mime).collect();
        request.check_audio_support(&self.name, &supported)?;
        self.require_key()?;
        if self.kind == ProviderKind::Local {
            refuse_cloud_name(&request.model)?;
        }
        if self.dialect == Dialect::OpenAi {
            let body = responses::body(&request);
            let resp = self.post("responses", &body, &request.model).await?;
            return Ok(sse_chat_stream(
                &self.name,
                resp.bytes_stream().boxed(),
                self.first_chunk_timeout,
                self.idle_timeout,
                responses::EventHandler::new(&self.name),
            ));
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
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking: Option<Thinking>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<ApiTool<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    response_format: Option<ApiResponseFormat<'a>>,
}

#[derive(Serialize)]
struct Thinking {
    #[serde(rename = "type")]
    kind: &'static str,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    reasoning_content: Option<&'a str>,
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
            reasoning_content: m.source.reasoning.as_deref(),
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
            // Some servers put the HTTP status they would have sent here.
            let status = error.get("code").and_then(serde_json::Value::as_u64);
            if let Some(status @ (400 | 401 | 403 | 413 | 429)) = status {
                let ctx = ErrorContext {
                    provider: &self.provider,
                    model: None,
                    secret: None,
                    limits: None,
                };
                return Err(http::classify(&ctx, status as u16, data, None));
            }
            return Err(ProviderError::Upstream {
                provider: self.provider.clone(),
                message,
            });
        }
        if let Some(usage) = chunk.usage {
            self.usage = Some(usage.into());
        }
        if let (Some(usage), Some(timings)) = (&mut self.usage, chunk.timings) {
            usage.eval_duration_ms = timings.predicted_ms.and_then(whole);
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
    /// llama.cpp server only.
    timings: Option<Timings>,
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
    prompt_tokens_details: Option<PromptDetails>,
    completion_tokens_details: Option<CompletionDetails>,
    /// Billed amount (OpenRouter).
    cost: Option<f64>,
}

#[derive(Deserialize)]
struct PromptDetails {
    cached_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct CompletionDetails {
    reasoning_tokens: Option<u64>,
}

#[derive(Deserialize)]
struct Timings {
    predicted_ms: Option<f64>,
}

/// A server's number as a whole one; `None` for anything out of range.
fn whole(n: f64) -> Option<u64> {
    // Exact up to 2^53, far beyond any real duration or cost.
    (0.0..=9_007_199_254_740_992.0)
        .contains(&n)
        .then_some(n.round() as u64)
}

impl From<ApiUsage> for Usage {
    fn from(u: ApiUsage) -> Self {
        Self {
            prompt_tokens: u.prompt_tokens,
            completion_tokens: u.completion_tokens,
            cached_tokens: u.prompt_tokens_details.and_then(|d| d.cached_tokens),
            reasoning_tokens: u.completion_tokens_details.and_then(|d| d.reasoning_tokens),
            cost_micros: u.cost.and_then(|c| whole(c * 1e6)),
            ..Self::default()
        }
    }
}

/// `GET key` of OpenRouter. Amounts are credits.
#[derive(Deserialize)]
struct OpenRouterKey {
    data: OpenRouterKeyData,
}

#[derive(Deserialize)]
struct OpenRouterKeyData {
    limit: Option<f64>,
    limit_remaining: Option<f64>,
    usage_daily: Option<f64>,
    usage_weekly: Option<f64>,
    usage_monthly: Option<f64>,
}

impl From<OpenRouterKeyData> for AccountBalance {
    fn from(k: OpenRouterKeyData) -> Self {
        Self {
            currency: "credits".into(),
            remaining: k.limit_remaining,
            limit: k.limit,
            used_today: k.usage_daily,
            used_this_week: k.usage_weekly,
            used_this_month: k.usage_monthly,
        }
    }
}

/// `GET /user/balance` of DeepSeek. Amounts are decimal text.
#[derive(Deserialize)]
struct DeepSeekBalance {
    #[serde(default)]
    balance_infos: Vec<DeepSeekBalanceInfo>,
}

#[derive(Deserialize)]
struct DeepSeekBalanceInfo {
    currency: String,
    total_balance: String,
}

impl From<DeepSeekBalanceInfo> for AccountBalance {
    fn from(b: DeepSeekBalanceInfo) -> Self {
        Self {
            currency: b.currency.chars().take(16).collect(),
            remaining: b.total_balance.parse().ok().filter(|n: &f64| n.is_finite()),
            ..Self::default()
        }
    }
}

/// `GET /api/v1/models` of LM Studio.
#[derive(Deserialize)]
struct LmStudioModels {
    #[serde(default)]
    models: Vec<LmStudioModel>,
}

#[derive(Deserialize)]
struct LmStudioModel {
    #[serde(rename = "type")]
    kind: Option<String>,
    key: String,
    display_name: Option<String>,
    size_bytes: Option<u64>,
    params_string: Option<String>,
    quantization: Option<LmStudioQuantization>,
    max_context_length: Option<u64>,
    #[serde(default)]
    loaded_instances: Vec<LmStudioInstance>,
    capabilities: Option<LmStudioCapabilities>,
}

#[derive(Deserialize)]
struct LmStudioQuantization {
    name: Option<String>,
}

#[derive(Deserialize)]
struct LmStudioInstance {
    id: String,
    config: Option<LmStudioInstanceConfig>,
}

#[derive(Deserialize)]
struct LmStudioInstanceConfig {
    context_length: Option<u64>,
}

#[derive(Deserialize)]
struct LmStudioCapabilities {
    vision: Option<bool>,
    trained_for_tool_use: Option<bool>,
    reasoning: Option<serde_json::Value>,
}

impl LmStudioModel {
    /// Adds what is known to the listed model, which carries either the
    /// model's key or the name of a loaded instance. Models that cannot chat
    /// leave the list.
    fn apply(self, models: &mut Vec<ModelInfo>) {
        let named = |id: &str| id == self.key || self.loaded_instances.iter().any(|i| i.id == id);
        if self.kind.as_deref().is_some_and(|k| k != "llm") {
            models.retain(|m| !named(&m.id));
            return;
        }
        for m in models.iter_mut().filter(|m| named(&m.id)) {
            // The loaded size counts; the maximum only says what could be.
            let loaded = self
                .loaded_instances
                .iter()
                .filter(|i| i.id == m.id || self.loaded_instances.len() == 1)
                .find_map(|i| i.config.as_ref()?.context_length);
            if let Some(name) = self.display_name.as_ref().filter(|n| !n.trim().is_empty()) {
                m.display_name.clone_from(name);
            }
            m.size_bytes = self.size_bytes;
            m.parameter_size.clone_from(&self.params_string);
            m.quantization = self.quantization.as_ref().and_then(|q| q.name.clone());
            m.capabilities.context_window =
                loaded.or(self.max_context_length).and_then(token_limit);
            if let Some(c) = &self.capabilities {
                m.capabilities.vision = c.vision;
                m.capabilities.tool_calling = c.trained_for_tool_use;
                m.capabilities.reasoning = Some(c.reasoning.is_some());
            }
        }
    }
}

/// `GET /props` of the llama.cpp server.
#[derive(Deserialize)]
struct LlamaProps {
    #[serde(default)]
    modalities: LlamaModalities,
    #[serde(default)]
    chat_template_caps: LlamaTemplateCaps,
}

#[derive(Deserialize, Default)]
struct LlamaModalities {
    vision: Option<bool>,
    audio: Option<bool>,
}

#[derive(Deserialize, Default)]
struct LlamaTemplateCaps {
    supports_tools: Option<bool>,
}

fn token_limit(n: u64) -> Option<u32> {
    u32::try_from(n).ok().filter(|n| *n > 0)
}

/// The list, in the protocol's envelope or (as Mistral's reference shows it)
/// bare.
#[derive(Deserialize)]
#[serde(untagged)]
enum ModelsBody {
    Bare(Vec<serde_json::Value>),
    Enveloped {
        #[serde(default)]
        data: Vec<serde_json::Value>,
    },
}

impl ModelsBody {
    fn entries(self) -> Vec<serde_json::Value> {
        match self {
            Self::Bare(data) | Self::Enveloped { data } => data,
        }
    }
}

/// One entry of `GET /models`. Only `id` is part of the base protocol; the
/// other fields are extensions (OpenRouter, Mistral and the llama.cpp server
/// publish some) and are used for capabilities when present.
#[derive(Deserialize)]
struct ModelEntry {
    id: String,
    name: Option<String>,
    context_length: Option<u64>,
    architecture: Option<Architecture>,
    supported_parameters: Option<Vec<String>>,
    top_provider: Option<TopProvider>,
    /// Mistral.
    max_context_length: Option<u64>,
    /// Mistral: an object of flags. Other servers use other shapes, which
    /// are ignored.
    #[serde(default)]
    capabilities: serde_json::Value,
    /// llama.cpp server; `null` while the model loads.
    meta: Option<LlamaMeta>,
}

#[derive(Deserialize)]
struct LlamaMeta {
    /// Context the server was started with.
    n_ctx: Option<u64>,
    n_params: Option<u64>,
    size: Option<u64>,
    ftype: Option<String>,
}

/// `630167424` as `630M`, the way model names write it.
fn parameter_size(n: u64) -> String {
    if n >= 1_000_000_000 {
        format!("{:.1}B", n as f64 / 1e9)
    } else {
        format!("{}M", n / 1_000_000)
    }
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
    fn flag(&self, name: &str) -> Option<bool> {
        self.capabilities.get(name)?.as_bool()
    }

    /// Models that declare their output modalities without text (image
    /// generators, for example), or that they cannot chat, are left out.
    fn chats(&self) -> bool {
        if self.flag("completion_chat") == Some(false) {
            return false;
        }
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
            vision: has(&input, "image").or(m.flag("vision")),
            audio_input: has(&input, "audio"),
            tool_calling: has(&m.supported_parameters, "tools").or(m.flag("function_calling")),
            structured_output: has(&m.supported_parameters, "structured_outputs"),
            reasoning: has(&m.supported_parameters, "reasoning").or(m.flag("reasoning")),
            context_window: m
                .context_length
                .or(m.max_context_length)
                .or(m.meta.as_ref().and_then(|meta| meta.n_ctx))
                .and_then(token_limit),
            max_output_tokens: m
                .top_provider
                .and_then(|t| t.max_completion_tokens)
                .and_then(token_limit),
            ..ModelCapabilities::default()
        };
        let display_name = m
            .name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| m.id.clone());
        ModelInfo {
            id: m.id,
            display_name,
            size_bytes: m.meta.as_ref().and_then(|meta| meta.size),
            family: None,
            parameter_size: m
                .meta
                .as_ref()
                .and_then(|meta| meta.n_params)
                .map(parameter_size),
            quantization: m.meta.and_then(|meta| meta.ftype),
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
            dialect: Dialect::Generic,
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
        assert!(entry.chats());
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
        assert!(!entry.chats());
    }
}
