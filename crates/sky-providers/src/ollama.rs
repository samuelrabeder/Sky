//! [Ollama](https://ollama.com) provider using its native REST API.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use futures_util::stream::{self, BoxStream, StreamExt};
use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use url::Url;

use crate::http::{
    body_error, build_client, invalid_response, join, json_body, parse_base_url, read_json_limited,
    request_error, send_checked, timeout_error, with_json, ErrorContext, LIST_TIMEOUT,
};
use crate::ndjson::{LineTooLong, NdjsonDecoder};
use crate::retry::{retry_initial, RetryPolicy};
use crate::tool_stream::ToolCalls;
use crate::types::{
    cloud_model_refused, merge_system_runs, object_arguments, refuse_cloud_name, OutgoingMessage,
};
use crate::{
    is_cloud_model_name, validate_model_name, ChatEvent, ChatRequest, ChatStream, KeepAlive,
    LoadedModel, ModelArchitecture, ModelCapabilities, ModelDetails, ModelInfo, ModelManager,
    Provider, ProviderError, ProviderInfo, ProviderKind, ProviderStatus, PullEvent, PullStream,
    ResponseFormat, Role, ToolDefinition, Usage, MAX_LICENSE_CHARS,
};

pub use crate::http::{
    DEFAULT_FIRST_CHUNK_TIMEOUT, DEFAULT_IDLE_TIMEOUT, DEFAULT_PULL_IDLE_TIMEOUT,
};

pub const DEFAULT_BASE_URL: &str = "http://127.0.0.1:11434";
pub const PROVIDER_ID: &str = "ollama";
const PROVIDER_NAME: &str = "Ollama";
/// Time allowed for one `/api/show` call while listing models.
const SHOW_TIMEOUT: Duration = Duration::from_secs(5);
/// How many `/api/show` calls run at the same time.
const SHOW_CONCURRENCY: usize = 4;
/// `/api/show` responses embed tokenizer tables and can be large.
const SHOW_BODY_LIMIT: usize = 64 * 1024 * 1024;
/// `/api/ps` lists a handful of models; anything larger is not a real reply.
const PS_BODY_LIMIT: usize = 1024 * 1024;

pub struct OllamaProvider {
    id: String,
    name: String,
    kind: ProviderKind,
    client: reqwest::Client,
    base_url: Url,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
    pull_idle_timeout: Duration,
    retry: RetryPolicy,
}

impl fmt::Debug for OllamaProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OllamaProvider")
            .field("id", &self.id)
            .field("endpoint", &self.base_url.as_str())
            .finish_non_exhaustive()
    }
}

impl OllamaProvider {
    /// Creates a provider for the Ollama server at `base_url`
    /// (for example `http://127.0.0.1:11434`).
    ///
    /// The URL must be `http` or `https` and must not embed credentials, a
    /// query string or a fragment. Redirects are never followed, and loopback
    /// servers are contacted directly even when a system proxy is configured.
    pub fn new(base_url: &str) -> Result<Self, ProviderError> {
        // Error messages deliberately do not echo `base_url`: it may hold secrets.
        let base_url = parse_base_url(base_url, PROVIDER_NAME, false)?;
        let client = build_client(&base_url)?;
        Ok(Self {
            id: PROVIDER_ID.into(),
            name: PROVIDER_NAME.into(),
            kind: ProviderKind::Local,
            client,
            base_url,
            first_chunk_timeout: DEFAULT_FIRST_CHUNK_TIMEOUT,
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            pull_idle_timeout: DEFAULT_PULL_IDLE_TIMEOUT,
            retry: RetryPolicy::default(),
        })
    }

    /// Overrides the provider id, display name and kind (several instances
    /// may coexist).
    #[must_use]
    pub fn with_identity(
        mut self,
        id: impl Into<String>,
        name: impl Into<String>,
        kind: ProviderKind,
    ) -> Self {
        self.id = id.into();
        self.name = name.into();
        self.kind = kind;
        self
    }

    /// Overrides how long a chat may wait for its first response data and,
    /// afterwards, for each following chunk. Exceeding either yields
    /// [`ProviderError::Timeout`].
    #[must_use]
    pub fn with_stream_timeouts(mut self, first_chunk: Duration, idle: Duration) -> Self {
        self.first_chunk_timeout = first_chunk;
        self.idle_timeout = idle;
        self
    }

    /// Overrides how long a model download may stay silent between progress
    /// records (default [`DEFAULT_PULL_IDLE_TIMEOUT`]). Chat is not affected.
    #[must_use]
    pub fn with_pull_idle_timeout(mut self, idle: Duration) -> Self {
        self.pull_idle_timeout = idle;
        self
    }

    /// Overrides the retry policy of the initial chat request.
    #[must_use]
    pub fn with_retry_policy(mut self, policy: RetryPolicy) -> Self {
        self.retry = policy;
        self
    }

    fn url(&self, path: &str) -> Url {
        join(&self.base_url, path)
    }

    fn ctx<'a>(&'a self, model: Option<&'a str>) -> ErrorContext<'a> {
        ErrorContext {
            provider: &self.name,
            model,
            secret: None,
            limits: None,
        }
    }

    /// Adds a hint to connection failures, which usually mean the server is
    /// not running.
    fn with_hint(&self, err: ProviderError) -> ProviderError {
        match err {
            ProviderError::Unreachable {
                provider,
                endpoint,
                message,
            } => ProviderError::Unreachable {
                provider,
                endpoint,
                message: format!("{message} (is {} running?)", self.name),
            },
            other => other,
        }
    }

    /// Whether this instance promises that chats stay on this computer. Any
    /// other instance is already treated as remote everywhere.
    fn is_local(&self) -> bool {
        self.kind == ProviderKind::Local
    }

    /// Refuses models a local server would forward to Ollama's cloud: Sky
    /// calls this provider local, so it neither redacts nor asks for consent.
    ///
    /// The name covers what the server forwards without a model on disk;
    /// `/api/show` covers local names that point to a remote model. A server
    /// without `/api/show` (404) has no such models. Every other failure stops
    /// the chat, because the answer is then unknown.
    async fn refuse_cloud_model(&self, model: &str) -> Result<(), ProviderError> {
        if !self.is_local() {
            return Ok(());
        }
        refuse_cloud_name(model)?;
        let request = self
            .client
            .post(self.url("api/show"))
            .json(&serde_json::json!({ "model": model }));
        let resp = match send_checked(self.ctx(None), &self.base_url, request, LIST_TIMEOUT).await {
            Ok(resp) => resp,
            Err(ProviderError::Http { status: 404, .. } | ProviderError::ModelNotFound(_)) => {
                return Ok(())
            }
            Err(e) => return Err(self.with_hint(e)),
        };
        let shown: RemoteModel =
            read_json_limited(&self.name, "/api/show", resp, SHOW_BODY_LIMIT).await?;
        if shown.is_remote() {
            return Err(cloud_model_refused(model));
        }
        Ok(())
    }

    /// Asks the server what one model can do. Any failure yields `None`: a
    /// model with unknown capabilities is still usable.
    async fn show(&self, model: &str) -> Option<(ModelCapabilities, Option<ModelArchitecture>)> {
        let request = self
            .client
            .post(self.url("api/show"))
            .json(&serde_json::json!({ "model": model }));
        let resp = send_checked(self.ctx(None), &self.base_url, request, SHOW_TIMEOUT)
            .await
            .ok()?;
        let body: ShowBody = read_json_limited(&self.name, "/api/show", resp, SHOW_BODY_LIMIT)
            .await
            .ok()?;
        let arch = body
            .model_info
            .as_ref()
            .and_then(ShowModelInfo::architecture);
        Some((body.capabilities(), arch))
    }
}

#[async_trait]
impl Provider for OllamaProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind,
            endpoint: self.base_url.to_string(),
        }
    }

    async fn status(&self) -> ProviderStatus {
        let resp = tokio::time::timeout(
            crate::http::STATUS_TIMEOUT,
            self.client.get(self.url("api/version")).send(),
        )
        .await;
        match resp {
            Ok(Ok(r)) if r.status().is_success() => ProviderStatus::Available {
                version: r.json::<VersionBody>().await.ok().map(|v| v.version),
            },
            Ok(Ok(r)) => ProviderStatus::Unavailable {
                reason: format!("HTTP {}", r.status().as_u16()),
            },
            Ok(Err(e)) => ProviderStatus::Unavailable {
                reason: self
                    .with_hint(request_error(&self.name, &self.base_url, &e))
                    .to_string(),
            },
            Err(_) => ProviderStatus::Unavailable {
                reason: "request timed out".into(),
            },
        }
    }

    async fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        let request = self.client.get(self.url("api/tags"));
        let resp = send_checked(self.ctx(None), &self.base_url, request, LIST_TIMEOUT)
            .await
            .map_err(|e| self.with_hint(e))?;
        let body: TagsBody =
            read_json_limited(&self.name, "/api/tags", resp, SHOW_BODY_LIMIT).await?;
        // Dropped before `/api/show`, which the server would forward too.
        let mut models: Vec<ModelInfo> = body
            .models
            .into_iter()
            .filter(|m| !self.is_local() || !(is_cloud_model_name(&m.name) || m.remote.is_remote()))
            .map(Into::into)
            .collect();
        let ids: Vec<String> = models.iter().map(|m| m.id.clone()).collect();
        let shown: Vec<(
            usize,
            Option<(ModelCapabilities, Option<ModelArchitecture>)>,
        )> = stream::iter(ids.into_iter().enumerate())
            .map(|(i, id)| async move { (i, self.show(&id).await) })
            .buffer_unordered(SHOW_CONCURRENCY)
            .collect()
            .await;
        for (i, shown) in shown {
            if let Some((caps, arch)) = shown {
                models[i].capabilities = caps;
                models[i].architecture = arch;
            }
        }
        models.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(models)
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatStream, ProviderError> {
        request.validate_structure()?;
        // The chat API documents images as the only attachment.
        request.check_audio_support(&self.name, &[])?;
        let messages = merge_system_runs(&request.messages)
            .into_iter()
            .map(|m| ApiMessage::new(m, &self.name))
            .collect::<Result<Vec<_>, _>>()?;
        let body = ChatBody {
            model: &request.model,
            messages,
            stream: true,
            // `false` matters: a thinking model reasons by default, and short
            // requests such as titles would end before the first word.
            think: request.think,
            options: Options::from_request(&request),
            keep_alive: request
                .runtime
                .and_then(|r| r.keep_alive)
                .map(keep_alive_value),
            tools: request.tools.iter().map(ApiTool::from).collect(),
            format: request.response_format.as_ref().map(|f| match f {
                ResponseFormat::Json => ApiFormat::Json("json"),
                ResponseFormat::JsonSchema { schema, .. } => ApiFormat::Schema(schema),
            }),
        };
        self.refuse_cloud_model(&request.model).await?;
        // Response headers may only arrive once the model is loaded, so they
        // share the first-chunk budget.
        let url = self.url("api/chat");
        let body = json_body(&body)?;
        let resp = retry_initial(&self.retry, || {
            send_checked(
                self.ctx(Some(&request.model)),
                &self.base_url,
                with_json(self.client.post(url.clone()), &body),
                self.first_chunk_timeout,
            )
        })
        .await
        .map_err(|e| self.with_hint(e))?;
        Ok(parse_chat_stream(
            self.name.clone(),
            resp.bytes_stream().boxed(),
            self.first_chunk_timeout,
            self.idle_timeout,
        ))
    }

    fn model_manager(&self) -> Option<&dyn ModelManager> {
        Some(self)
    }
}

#[async_trait]
impl ModelManager for OllamaProvider {
    async fn details(&self, model: &str) -> Result<ModelDetails, ProviderError> {
        validate_model_name(model)?;
        let request = self
            .client
            .post(self.url("api/show"))
            .json(&serde_json::json!({ "model": model }));
        let resp = send_checked(self.ctx(Some(model)), &self.base_url, request, LIST_TIMEOUT)
            .await
            .map_err(|e| self.with_hint(e))?;
        let shown: ShowBody =
            read_json_limited(&self.name, "/api/show", resp, SHOW_BODY_LIMIT).await?;
        // `/api/show` does not report the size on disk; the model list does.
        let listed = self.tag_entry(model).await;
        Ok(shown.into_details(model, listed))
    }

    async fn pull(&self, model: &str) -> Result<PullStream, ProviderError> {
        validate_model_name(model)?;
        if self.is_local() {
            refuse_cloud_name(model)?;
        }
        // No retry: a pull is long-running and the server resumes partial
        // layers when the user simply starts it again.
        let request = self
            .client
            .post(self.url("api/pull"))
            .json(&serde_json::json!({ "model": model, "stream": true }));
        let resp = send_checked(
            self.ctx(Some(model)),
            &self.base_url,
            request,
            self.first_chunk_timeout,
        )
        .await
        .map_err(|e| self.with_hint(e))?;
        Ok(parse_pull_stream(
            self.name.clone(),
            resp.bytes_stream().boxed(),
            self.first_chunk_timeout,
            self.pull_idle_timeout,
        ))
    }

    async fn delete(&self, model: &str) -> Result<(), ProviderError> {
        validate_model_name(model)?;
        let request = self
            .client
            .delete(self.url("api/delete"))
            .json(&serde_json::json!({ "model": model }));
        send_checked(self.ctx(Some(model)), &self.base_url, request, LIST_TIMEOUT)
            .await
            .map_err(|e| self.with_hint(e))?;
        Ok(())
    }

    async fn loaded(&self) -> Result<Vec<LoadedModel>, ProviderError> {
        let request = self.client.get(self.url("api/ps"));
        let resp = send_checked(self.ctx(None), &self.base_url, request, LIST_TIMEOUT)
            .await
            .map_err(|e| self.with_hint(e))?;
        let body: PsBody = read_json_limited(&self.name, "/api/ps", resp, PS_BODY_LIMIT).await?;
        Ok(body
            .models
            .into_iter()
            .filter_map(PsModel::into_loaded)
            .collect())
    }

    async fn unload(&self, model: &str) -> Result<(), ProviderError> {
        validate_model_name(model)?;
        // An empty generate request with `keep_alive: 0` releases the model.
        let request = self
            .client
            .post(self.url("api/generate"))
            .json(&serde_json::json!({ "model": model, "keep_alive": 0 }));
        send_checked(self.ctx(Some(model)), &self.base_url, request, LIST_TIMEOUT)
            .await
            .map_err(|e| self.with_hint(e))?;
        Ok(())
    }
}

/// Reply of `GET /api/ps`.
#[derive(Deserialize)]
struct PsBody {
    #[serde(default)]
    models: Vec<PsModel>,
}

#[derive(Deserialize)]
struct PsModel {
    // Current servers send both; older ones only `name`.
    name: Option<String>,
    model: Option<String>,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    size_vram: u64,
}

impl PsModel {
    fn into_loaded(self) -> Option<LoadedModel> {
        let id = self.name.or(self.model).filter(|n| !n.is_empty())?;
        Some(LoadedModel {
            id,
            size_bytes: self.size,
            vram_bytes: self.size_vram.min(self.size),
        })
    }
}

impl OllamaProvider {
    /// The `/api/tags` entry of `model`, if the list can be fetched.
    async fn tag_entry(&self, model: &str) -> Option<TagModel> {
        let request = self.client.get(self.url("api/tags"));
        let resp = send_checked(self.ctx(None), &self.base_url, request, LIST_TIMEOUT)
            .await
            .ok()?;
        let body: TagsBody = read_json_limited(&self.name, "/api/tags", resp, SHOW_BODY_LIMIT)
            .await
            .ok()?;
        body.models.into_iter().find(|m| m.name == model)
    }
}

struct StreamState<T, D> {
    decode: D,
    provider: String,
    bytes: BoxStream<'static, reqwest::Result<Bytes>>,
    decoder: NdjsonDecoder,
    pending: VecDeque<Result<T, ProviderError>>,
    finished: bool,
    /// Whether any body data arrived yet; selects which timeout applies.
    started: bool,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
}

fn parse_chat_stream(
    provider: String,
    bytes: BoxStream<'static, reqwest::Result<Bytes>>,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
) -> ChatStream {
    let mut decoder = ChatDecoder::new(&provider);
    ndjson_stream(
        provider,
        bytes,
        first_chunk_timeout,
        idle_timeout,
        move |provider, line| decoder.decode(provider, line),
        |event| matches!(event, ChatEvent::Done { .. }),
    )
}

fn parse_pull_stream(
    provider: String,
    bytes: BoxStream<'static, reqwest::Result<Bytes>>,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
) -> PullStream {
    ndjson_stream(
        provider,
        bytes,
        first_chunk_timeout,
        idle_timeout,
        decode_pull_line,
        |event| matches!(event, PullEvent::Done),
    )
}

/// Decodes a newline-delimited JSON body into events; `decode` turns one
/// record into zero or more results and may keep state across records. The
/// first record has `first_chunk_timeout` to arrive, every later chunk
/// `idle_timeout`. The stream ends after the first error or after an event
/// `is_last` accepts; a body that ends before that is an error. Dropping the
/// stream drops the response, which cancels the request.
fn ndjson_stream<T, D>(
    provider: String,
    bytes: BoxStream<'static, reqwest::Result<Bytes>>,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
    decode: D,
    is_last: fn(&T) -> bool,
) -> BoxStream<'static, Result<T, ProviderError>>
where
    T: Send + 'static,
    D: FnMut(&str, &[u8]) -> Vec<Result<T, ProviderError>> + Send + 'static,
{
    let state = StreamState {
        decode,
        provider,
        bytes,
        decoder: NdjsonDecoder::default(),
        pending: VecDeque::new(),
        finished: false,
        started: false,
        first_chunk_timeout,
        idle_timeout,
    };
    stream::unfold(state, move |mut st| async move {
        loop {
            if let Some(item) = st.pending.pop_front() {
                if item.as_ref().map_or(true, is_last) {
                    st.finished = true;
                    st.pending.clear();
                }
                return Some((item, st));
            }
            if st.finished {
                return None;
            }
            let limit = if st.started {
                st.idle_timeout
            } else {
                st.first_chunk_timeout
            };
            match tokio::time::timeout(limit, st.bytes.next()).await {
                Err(_elapsed) => {
                    st.pending.push_back(Err(timeout_error(
                        &st.provider,
                        format!("no data received for {limit:?}"),
                    )));
                }
                Ok(Some(Ok(chunk))) => {
                    st.started = true;
                    match st.decoder.push(&chunk) {
                        Ok(lines) => {
                            for line in lines {
                                let decoded = (st.decode)(&st.provider, &line);
                                st.pending.extend(decoded);
                            }
                        }
                        Err(LineTooLong { limit }) => st.pending.push_back(Err(invalid_response(
                            &st.provider,
                            format!("stream record exceeds {limit} bytes"),
                        ))),
                    }
                }
                Ok(Some(Err(e))) => {
                    st.pending.push_back(Err(body_error(&st.provider, &e)));
                }
                Ok(None) => {
                    if let Some(line) = st.decoder.finish() {
                        let decoded = (st.decode)(&st.provider, &line);
                        st.pending.extend(decoded);
                    }
                    if st.pending.is_empty() {
                        st.pending.push_back(Err(invalid_response(
                            &st.provider,
                            "stream ended before completion",
                        )));
                    }
                }
            }
        }
    })
    .boxed()
}

/// Turns one `/api/pull` record into at most one event. `"success"` is the
/// server's final status.
fn decode_pull_line(provider: &str, line: &[u8]) -> Vec<Result<PullEvent, ProviderError>> {
    let chunk: PullChunk = match serde_json::from_slice(line) {
        Ok(c) => c,
        Err(e) => {
            return vec![Err(invalid_response(
                provider,
                format!("bad stream record: {e}"),
            ))]
        }
    };
    if let Some(message) = chunk.error {
        return vec![Err(ProviderError::Upstream {
            provider: provider.into(),
            message,
        })];
    }
    match chunk.status {
        Some(status) if status == "success" => vec![Ok(PullEvent::Done)],
        Some(status) if !status.is_empty() => vec![Ok(PullEvent::Progress {
            status,
            digest: chunk.digest.filter(|d| !d.is_empty()),
            total: chunk.total,
            completed: chunk.completed,
        })],
        _ => Vec::new(),
    }
}

/// Decodes the records of one `/api/chat` stream. Tool calls arrive
/// complete in `message.tool_calls` (each with an object of arguments) and
/// get ids and limits per reply from [`ToolCalls`].
struct ChatDecoder {
    tool_calls: ToolCalls,
}

impl ChatDecoder {
    fn new(provider: &str) -> Self {
        Self {
            tool_calls: ToolCalls::new(provider),
        }
    }

    /// Turns one NDJSON record into events: reasoning, text, tool calls,
    /// then `Done` for the final record (`done: true`), which may itself
    /// carry text. Nothing follows an error.
    fn decode(&mut self, provider: &str, line: &[u8]) -> Vec<Result<ChatEvent, ProviderError>> {
        let chunk: ChatChunk = match serde_json::from_slice(line) {
            Ok(c) => c,
            Err(e) => {
                return vec![Err(invalid_response(
                    provider,
                    format!("bad stream record: {e}"),
                ))]
            }
        };
        if let Some(message) = chunk.error {
            return vec![Err(ProviderError::Upstream {
                provider: provider.into(),
                message,
            })];
        }
        let mut events = Vec::with_capacity(2);
        let (thinking, content, tool_calls) = chunk
            .message
            .map(|m| (m.thinking, m.content, m.tool_calls))
            .unwrap_or_default();
        if let Some(thinking) = thinking.filter(|t| !t.is_empty()) {
            events.push(Ok(ChatEvent::Reasoning { content: thinking }));
        }
        if !content.is_empty() {
            events.push(Ok(ChatEvent::Delta { content }));
        }
        for call in tool_calls {
            match self.tool_calls.complete(
                call.id,
                call.function.name,
                call.function.arguments,
                None,
            ) {
                Ok(call) => events.push(Ok(ChatEvent::ToolCall(call))),
                Err(e) => {
                    events.push(Err(e));
                    return events;
                }
            }
        }
        if chunk.done {
            events.push(Ok(ChatEvent::Done {
                finish_reason: chunk.done_reason,
                usage: Some(Usage {
                    prompt_tokens: chunk.prompt_eval_count,
                    cached_tokens: chunk.prompt_eval_cached_count,
                    completion_tokens: chunk.eval_count,
                    total_duration_ms: chunk.total_duration.map(|ns| ns / 1_000_000),
                    eval_duration_ms: chunk.eval_duration.map(|ns| ns / 1_000_000),
                    ..Usage::default()
                }),
            }));
        }
        events
    }
}

#[derive(Serialize)]
struct ChatBody<'a> {
    model: &'a str,
    messages: Vec<ApiMessage<'a>>,
    stream: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    think: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    options: Option<Options>,
    #[serde(skip_serializing_if = "Option::is_none")]
    keep_alive: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<ApiTool<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<ApiFormat<'a>>,
}

/// `"json"` or a JSON schema object.
#[derive(Serialize)]
#[serde(untagged)]
enum ApiFormat<'a> {
    Json(&'static str),
    Schema(&'a serde_json::Value),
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

/// Ollama takes images as bare base64 strings in `images`; the MIME type is
/// not sent. Tool calls carry their arguments as an object and no id; a
/// tool result names its tool in `tool_name` (the protocol has no call id).
#[derive(Serialize)]
struct ApiMessage<'a> {
    role: Role,
    content: Cow<'a, str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    images: Vec<&'a str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tool_calls: Vec<ApiToolCall<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_name: Option<&'a str>,
}

#[derive(Serialize)]
struct ApiToolCall<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    function: ApiCallFunction<'a>,
}

#[derive(Serialize)]
struct ApiCallFunction<'a> {
    name: &'a str,
    arguments: &'a serde_json::Map<String, serde_json::Value>,
}

impl<'a> ApiMessage<'a> {
    fn new(m: OutgoingMessage<'a>, provider: &str) -> Result<Self, ProviderError> {
        let tool_calls = m
            .source
            .tool_calls
            .iter()
            .map(|c| {
                Ok(ApiToolCall {
                    kind: "function",
                    function: ApiCallFunction {
                        name: &c.name,
                        arguments: object_arguments(c, provider)?,
                    },
                })
            })
            .collect::<Result<Vec<_>, ProviderError>>()?;
        Ok(Self {
            role: m.role,
            content: m.content,
            images: m.images.iter().map(|i| i.data.as_str()).collect(),
            tool_calls,
            tool_name: m.tool_name,
        })
    }
}

#[derive(Serialize)]
struct Options {
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_predict: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_ctx: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    num_gpu: Option<u32>,
}

impl Options {
    fn from_request(request: &ChatRequest) -> Option<Self> {
        let runtime = request.runtime.unwrap_or_default();
        let o = Self {
            temperature: request.temperature,
            num_predict: request.max_tokens,
            num_ctx: runtime.context,
            num_gpu: runtime.gpu_layers,
        };
        (o.temperature.is_some()
            || o.num_predict.is_some()
            || o.num_ctx.is_some()
            || o.num_gpu.is_some())
        .then_some(o)
    }
}

/// Ollama's `keep_alive`: `0` unloads at once, `-1` keeps the model loaded,
/// a duration string unloads after that idle time.
fn keep_alive_value(k: KeepAlive) -> serde_json::Value {
    match k {
        KeepAlive::Unload => serde_json::json!(0),
        KeepAlive::Seconds(s) => serde_json::json!(format!("{}s", s.max(1))),
        KeepAlive::Forever => serde_json::json!(-1),
    }
}

#[derive(Deserialize)]
struct ChatChunk {
    #[serde(default)]
    message: Option<ChunkMessage>,
    #[serde(default)]
    done: bool,
    done_reason: Option<String>,
    prompt_eval_count: Option<u64>,
    /// Part of `prompt_eval_count` (Ollama 0.40.26).
    prompt_eval_cached_count: Option<u64>,
    eval_count: Option<u64>,
    total_duration: Option<u64>,
    eval_duration: Option<u64>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct PullChunk {
    status: Option<String>,
    digest: Option<String>,
    total: Option<u64>,
    completed: Option<u64>,
    error: Option<String>,
}

#[derive(Deserialize)]
struct ChunkMessage {
    #[serde(default)]
    content: String,
    /// Reasoning text of models run with `"think": true`.
    thinking: Option<String>,
    #[serde(default)]
    tool_calls: Vec<ChunkToolCall>,
}

/// A complete tool call. `id` is not in the documented schema; it is used
/// when a server sends one.
#[derive(Deserialize)]
struct ChunkToolCall {
    id: Option<String>,
    function: ChunkFunction,
}

#[derive(Deserialize)]
struct ChunkFunction {
    #[serde(default)]
    name: String,
    #[serde(default)]
    arguments: serde_json::Value,
}

#[derive(Deserialize)]
struct VersionBody {
    version: String,
}

#[derive(Deserialize)]
struct TagsBody {
    #[serde(default)]
    models: Vec<TagModel>,
}

/// Where a model really runs, as `/api/tags` and `/api/show` report it; both
/// fields are absent for models on disk.
#[derive(Deserialize, Default)]
struct RemoteModel {
    remote_model: Option<String>,
    remote_host: Option<String>,
}

impl RemoteModel {
    fn is_remote(&self) -> bool {
        [&self.remote_model, &self.remote_host]
            .into_iter()
            .flatten()
            .any(|v| !v.is_empty())
    }
}

#[derive(Deserialize)]
struct TagModel {
    name: String,
    #[serde(flatten)]
    remote: RemoteModel,
    size: Option<u64>,
    modified_at: Option<String>,
    #[serde(default)]
    details: TagDetails,
}

#[derive(Deserialize, Default)]
struct TagDetails {
    family: Option<String>,
    parameter_size: Option<String>,
    quantization_level: Option<String>,
}

/// Reply of `POST /api/show`. Templates, parameters and tokenizer tables are
/// skipped while parsing.
#[derive(Deserialize)]
struct ShowBody {
    capabilities: Option<Vec<String>>,
    model_info: Option<ShowModelInfo>,
    #[serde(default)]
    details: ShowDetails,
    /// One entry per license layer.
    #[serde(default)]
    licenses: Vec<String>,
    /// Older servers send the licence text here.
    license: Option<String>,
    modified_at: Option<String>,
}

#[derive(Deserialize, Default)]
struct ShowDetails {
    format: Option<String>,
    family: Option<String>,
    families: Option<Vec<String>>,
    parameter_size: Option<String>,
    quantization_level: Option<String>,
}

impl ShowBody {
    fn capabilities(&self) -> ModelCapabilities {
        let mut caps = ModelCapabilities::default();
        // The server lists everything the model can do, so absence means no.
        if let Some(list) = &self.capabilities {
            let has = |name: &str| Some(list.iter().any(|c| c == name));
            caps.vision = has("vision");
            caps.audio_input = has("audio");
            caps.tool_calling = has("tools");
            caps.reasoning = has("thinking");
        }
        caps.context_window = self
            .model_info
            .as_ref()
            .and_then(ShowModelInfo::context_length)
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0);
        caps
    }

    fn into_details(self, id: &str, listed: Option<TagModel>) -> ModelDetails {
        let capabilities = self.capabilities();
        let architecture = self
            .model_info
            .as_ref()
            .and_then(ShowModelInfo::architecture);
        let non_empty = |s: Option<String>| s.filter(|s| !s.trim().is_empty());
        let license = if self.licenses.is_empty() {
            self.license
        } else {
            Some(self.licenses.join("\n"))
        };
        let (size_bytes, listed_modified) =
            listed.map_or((None, None), |m| (m.size, m.modified_at));
        let mut families: Vec<String> = self.details.families.unwrap_or_default();
        families.retain(|f| !f.is_empty());
        ModelDetails {
            id: id.to_owned(),
            family: non_empty(self.details.family),
            families,
            parameter_size: non_empty(self.details.parameter_size),
            quantization: non_empty(self.details.quantization_level),
            format: non_empty(self.details.format),
            size_bytes,
            modified_at: non_empty(self.modified_at).or(listed_modified),
            capabilities,
            license: non_empty(license).map(|l| l.chars().take(MAX_LICENSE_CHARS).collect()),
            architecture,
        }
    }
}

/// The parts of `model_info` that matter: the architecture name, every
/// `<arch>.context_length` entry and the numbers that size the KV cache.
#[derive(Default)]
struct ShowModelInfo {
    architecture: Option<String>,
    context_lengths: Vec<(String, u64)>,
    /// `<prefix>.<field>` entries for [`ARCH_FIELDS`], keyed by full name.
    shape: Vec<(String, u64)>,
}

/// Key suffixes (after `<arch>`) that describe the transformer shape.
const ARCH_FIELDS: [&str; 5] = [
    ".block_count",
    ".attention.head_count",
    ".attention.head_count_kv",
    ".attention.key_length",
    ".embedding_length",
];

impl ShowModelInfo {
    /// The text model's shape. Keys must carry the exact architecture
    /// prefix: vision towers add `<arch>.vision.*` entries that must not be
    /// mistaken for it. `None` unless layers, heads and the trained length
    /// are all known.
    fn architecture(&self) -> Option<ModelArchitecture> {
        let arch = self.architecture.as_deref()?;
        let get = |suffix: &str| -> Option<u32> {
            let key = format!("{arch}{suffix}");
            self.shape
                .iter()
                .find(|(k, _)| *k == key)
                .and_then(|(_, v)| u32::try_from(*v).ok())
        };
        let layers = get(".block_count").filter(|n| *n > 0)?;
        let heads = get(".attention.head_count").filter(|n| *n > 0)?;
        let kv_heads = get(".attention.head_count_kv")
            .filter(|n| *n > 0)
            .unwrap_or(heads);
        let head_dim = get(".attention.key_length")
            .or_else(|| get(".embedding_length").map(|e| e / heads))
            .filter(|n| *n > 0)?;
        let context_length = self
            .context_lengths
            .iter()
            .find(|(k, _)| *k == format!("{arch}.context_length"))
            .and_then(|(_, v)| u32::try_from(*v).ok())
            .filter(|n| *n > 0)?;
        Some(ModelArchitecture {
            layers,
            kv_heads,
            head_dim,
            context_length,
        })
    }

    /// Prefers the entry of the model's own architecture.
    fn context_length(&self) -> Option<u64> {
        let preferred = self
            .architecture
            .as_ref()
            .map(|a| format!("{a}.context_length"));
        self.context_lengths
            .iter()
            .find(|(k, _)| Some(k) == preferred.as_ref())
            .or_else(|| self.context_lengths.first())
            .map(|(_, v)| *v)
    }
}

impl<'de> Deserialize<'de> for ShowModelInfo {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = ShowModelInfo;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a model_info object")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut info = ShowModelInfo::default();
                while let Some(key) = map.next_key::<String>()? {
                    if key == "general.architecture" {
                        info.architecture = map.next_value::<Option<String>>()?;
                    } else if key.ends_with(".context_length") {
                        if let Some(n) = map.next_value::<Option<u64>>()? {
                            info.context_lengths.push((key, n));
                        }
                    } else if ARCH_FIELDS.iter().any(|f| key.ends_with(f)) {
                        // Arrays (per-layer head counts) are ignored.
                        if let Some(n) = map
                            .next_value::<Option<serde_json::Value>>()?
                            .and_then(|v| v.as_u64())
                        {
                            info.shape.push((key, n));
                        }
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(info)
            }
        }
        deserializer.deserialize_map(V)
    }
}

impl From<TagModel> for ModelInfo {
    fn from(m: TagModel) -> Self {
        let display_name = m.name.strip_suffix(":latest").unwrap_or(&m.name).to_owned();
        ModelInfo {
            id: m.name,
            display_name,
            size_bytes: m.size,
            family: m.details.family.filter(|s| !s.is_empty()),
            parameter_size: m.details.parameter_size.filter(|s| !s.is_empty()),
            quantization: m.details.quantization_level.filter(|s| !s.is_empty()),
            capabilities: ModelCapabilities::default(),
            architecture: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_urls() {
        assert!(OllamaProvider::new("not a url").is_err());
        assert!(OllamaProvider::new("ftp://localhost:11434").is_err());
    }

    #[test]
    fn rejects_credentials_in_url_without_echoing_them() {
        for url in [
            "http://user:s3cret@localhost:11434",
            "http://user@localhost:11434",
            "http://:s3cret@localhost:11434",
        ] {
            let err = OllamaProvider::new(url).expect_err(url);
            assert_eq!(err.code(), "config", "{url}");
            assert!(!err.to_string().contains("s3cret"), "{url}");
        }
    }

    #[test]
    fn joins_paths_under_base_prefix() {
        let p = OllamaProvider::new("http://host:1/proxy").unwrap();
        assert_eq!(p.url("api/tags").as_str(), "http://host:1/proxy/api/tags");
        assert_eq!(p.info().endpoint, "http://host:1/proxy/");
    }

    /// Decodes one record as the first of a reply.
    fn decode_line(provider: &str, line: &[u8]) -> Vec<Result<ChatEvent, ProviderError>> {
        ChatDecoder::new(provider).decode(provider, line)
    }

    fn only(mut events: Vec<Result<ChatEvent, ProviderError>>) -> Result<ChatEvent, ProviderError> {
        assert_eq!(events.len(), 1, "{events:?}");
        events.remove(0)
    }

    fn show(json: &str) -> ModelCapabilities {
        serde_json::from_str::<ShowBody>(json)
            .unwrap()
            .capabilities()
    }

    #[test]
    fn show_maps_capabilities_and_context_length() {
        let caps = show(
            r#"{"capabilities":["completion","vision","tools","thinking"],
                "model_info":{"general.architecture":"qwen3","qwen3.block_count":28,
                  "qwen3.context_length":40960,"tokenizer.ggml.tokens":["a","b"],
                  "general.parameter_count":8190000000}}"#,
        );
        assert!(caps.streaming);
        assert_eq!(caps.vision, Some(true));
        assert_eq!(caps.tool_calling, Some(true));
        assert_eq!(caps.reasoning, Some(true));
        assert_eq!(caps.audio_input, Some(false));
        assert_eq!(caps.structured_output, None);
        assert_eq!(caps.context_window, Some(40960));
        assert_eq!(caps.max_output_tokens, None);
    }

    #[test]
    fn show_completion_only_model_has_false_flags() {
        let caps =
            show(r#"{"capabilities":["completion"],"model_info":{"llama.context_length":512}}"#);
        assert_eq!(caps.vision, Some(false));
        assert_eq!(caps.tool_calling, Some(false));
        assert_eq!(caps.reasoning, Some(false));
        assert_eq!(caps.context_window, Some(512));
    }

    #[test]
    fn show_without_capability_list_leaves_flags_unknown() {
        // Servers older than the capabilities feature do not send the list.
        let caps = show(r#"{"details":{},"model_info":{"general.architecture":"llama"}}"#);
        assert_eq!(caps, ModelCapabilities::default());
    }

    #[test]
    fn show_prefers_the_context_length_of_the_models_architecture() {
        let caps = show(
            r#"{"model_info":{"clip.context_length":77,"general.architecture":"gemma3","gemma3.context_length":131072}}"#,
        );
        assert_eq!(caps.context_window, Some(131_072));
    }

    #[test]
    fn decodes_delta_done_and_error_records() {
        let delta = decode_line(
            "Ollama",
            br#"{"message":{"role":"assistant","content":"Hi"},"done":false}"#,
        );
        assert_eq!(
            only(delta).unwrap(),
            ChatEvent::Delta {
                content: "Hi".into()
            }
        );

        assert!(decode_line(
            "Ollama",
            br#"{"message":{"role":"assistant","content":""},"done":false}"#
        )
        .is_empty());

        let done = decode_line(
            "Ollama",
            br#"{"done":true,"done_reason":"stop","prompt_eval_count":5,"prompt_eval_cached_count":4,"eval_count":7,"total_duration":2500000000,"eval_duration":1900000000}"#,
        );
        assert_eq!(
            only(done).unwrap(),
            ChatEvent::Done {
                finish_reason: Some("stop".into()),
                usage: Some(Usage {
                    prompt_tokens: Some(5),
                    cached_tokens: Some(4),
                    completion_tokens: Some(7),
                    total_duration_ms: Some(2500),
                    eval_duration_ms: Some(1900),
                    ..Usage::default()
                }),
            }
        );

        let err = only(decode_line("Ollama", br#"{"error":"out of memory"}"#)).unwrap_err();
        assert_eq!(err.code(), "upstream");
    }

    #[test]
    fn thinking_becomes_reasoning_and_never_a_delta() {
        let only_thinking = decode_line(
            "Ollama",
            br#"{"message":{"role":"assistant","content":"","thinking":"Let me"},"done":false}"#,
        );
        assert_eq!(
            only(only_thinking).unwrap(),
            ChatEvent::Reasoning {
                content: "Let me".into()
            }
        );
        // `null` and absent thinking are ignored.
        assert!(decode_line(
            "Ollama",
            br#"{"message":{"role":"assistant","content":"","thinking":null},"done":false}"#
        )
        .is_empty());
        let both = decode_line(
            "Ollama",
            br#"{"message":{"role":"assistant","content":"A","thinking":"B"},"done":false}"#,
        );
        assert_eq!(both.len(), 2);
        assert_eq!(
            both[0].as_ref().unwrap(),
            &ChatEvent::Reasoning {
                content: "B".into()
            }
        );
        assert_eq!(
            both[1].as_ref().unwrap(),
            &ChatEvent::Delta {
                content: "A".into()
            }
        );
    }

    #[test]
    fn final_record_with_content_yields_delta_before_done() {
        let events = decode_line(
            "Ollama",
            br#"{"message":{"role":"assistant","content":"tail"},"done":true,"done_reason":"stop"}"#,
        );
        assert_eq!(events.len(), 2);
        assert_eq!(
            events[0].as_ref().unwrap(),
            &ChatEvent::Delta {
                content: "tail".into()
            }
        );
        assert!(matches!(events[1], Ok(ChatEvent::Done { .. })));
    }
}
