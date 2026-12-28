//! Provider for the Google Gemini API (`generativelanguage.googleapis.com`).

use std::borrow::Cow;
use std::fmt;
use std::time::Duration;

use async_trait::async_trait;
use futures_util::stream::StreamExt;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::http::{
    self, build_client, json_body, parse_base_url, read_json, send_checked, with_json,
    ErrorContext, Secret, DEFAULT_FIRST_CHUNK_TIMEOUT, DEFAULT_IDLE_TIMEOUT, LIST_TIMEOUT,
};
use crate::retry::{retry_initial, RetryPolicy};
use crate::sse::SseEvent;
use crate::sse_stream::{sse_chat_stream, SseHandler};
use crate::tool_stream::ToolCalls;
use crate::types::object_arguments;
use crate::{
    ChatEvent, ChatMessage, ChatRequest, ChatStream, ModelCapabilities, ModelInfo, Provider,
    ProviderError, ProviderInfo, ProviderKind, ProviderStatus, ResponseFormat, Role, Usage,
    ALLOWED_AUDIO_MIME_TYPES,
};

pub const DEFAULT_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
pub const PROVIDER_ID: &str = "gemini";
const PROVIDER_NAME: &str = "Google Gemini";
const KEY_HEADER: &str = "x-goog-api-key";
/// Largest request body sent with inline images or audio. The API documents
/// a 20 MB limit for the whole request (text, system instruction and inline
/// bytes); 20,000,000 bytes of serialized JSON stays below it in either
/// reading.
pub const MAX_INLINE_REQUEST_BYTES: usize = 20_000_000;
/// Image types the API documents for inline data, among the ones Sky sends.
/// GIF is not listed, so it is refused here instead of by the server.
const SUPPORTED_IMAGE_TYPES: [&str; 3] = ["image/png", "image/jpeg", "image/webp"];
const PAGE_SIZE: u32 = 1000;
/// Safety bound on model list pagination.
const MAX_PAGES: usize = 20;

pub struct GeminiProvider {
    id: String,
    name: String,
    client: reqwest::Client,
    base_url: Url,
    secret: Option<Secret>,
    first_chunk_timeout: Duration,
    idle_timeout: Duration,
    retry: RetryPolicy,
}

impl fmt::Debug for GeminiProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GeminiProvider")
            .field("id", &self.id)
            .field("endpoint", &self.base_url.as_str())
            .field("has_api_key", &self.secret.is_some())
            .finish_non_exhaustive()
    }
}

impl GeminiProvider {
    /// Creates a provider for `base_url` (normally [`DEFAULT_BASE_URL`]).
    /// Plain `http` is only accepted for loopback hosts. The key is sent in
    /// the `x-goog-api-key` header, never in the URL. Without a key every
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
        })
    }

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
            limits: None,
        }
    }

    fn authorize(&self, request: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        match &self.secret {
            Some(secret) => request.header(KEY_HEADER, secret.header_value()),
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

    /// `{base}/models` with optional query parameters.
    fn models_url(&self, query: &[(&str, &str)]) -> Url {
        let mut url = self
            .base_url
            .join("models")
            .expect("static API paths are valid relative URLs");
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        url
    }

    /// `{base}/models/{id}:streamGenerateContent?alt=sse`. The model id is
    /// percent-encoded as one path segment.
    fn stream_url(&self, model: &str) -> Url {
        let mut url = self.base_url.clone();
        url.path_segments_mut()
            .expect("http(s) URLs can be a base")
            .pop_if_empty()
            .push("models")
            .push(&format!("{model}:streamGenerateContent"));
        url.query_pairs_mut().append_pair("alt", "sse");
        url
    }
}

#[async_trait]
impl Provider for GeminiProvider {
    fn info(&self) -> ProviderInfo {
        ProviderInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: ProviderKind::Remote,
            endpoint: self.base_url.to_string(),
        }
    }

    async fn status(&self) -> ProviderStatus {
        if self.secret.is_none() {
            return ProviderStatus::Unavailable {
                reason: "API key missing".into(),
            };
        }
        let url = self.models_url(&[("pageSize", "1")]);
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
        let mut token: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let size = PAGE_SIZE.to_string();
            let mut query = vec![("pageSize", size.as_str())];
            if let Some(t) = &token {
                query.push(("pageToken", t.as_str()));
            }
            let request = self.authorize(self.client.get(self.models_url(&query)));
            let resp = send_checked(self.ctx(None), &self.base_url, request, LIST_TIMEOUT).await?;
            let page: ModelsPage = read_json(&self.name, "models", resp).await?;
            models.extend(
                page.models
                    .into_iter()
                    .filter(ApiModel::can_generate_content)
                    .map(ModelInfo::from),
            );
            match page.next_page_token.filter(|t| !t.is_empty()) {
                Some(next) => token = Some(next),
                None => break,
            }
        }
        models.sort_by(|a, b| a.id.cmp(&b.id));
        models.dedup_by(|a, b| a.id == b.id);
        Ok(models)
    }

    async fn chat(&self, request: ChatRequest) -> Result<ChatStream, ProviderError> {
        request.validate_structure()?;
        // Every audio type Sky accepts is among the documented ones.
        request.check_audio_support(&self.name, &ALLOWED_AUDIO_MIME_TYPES)?;
        self.require_key()?;
        let body = json_body(&build_body(&request)?)?;
        if body.len() > MAX_INLINE_REQUEST_BYTES {
            return Err(ProviderError::InvalidRequest(format!(
                "the request is larger than Gemini's {} MB limit for inline attachments; \
                 attach fewer or smaller images or recordings",
                MAX_INLINE_REQUEST_BYTES / 1_000_000
            )));
        }
        let url = self.stream_url(&request.model);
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
            ChunkHandler::new(&self.name),
        ))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GenerateBody<'a> {
    contents: Vec<Content<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    system_instruction: Option<Content<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    generation_config: Option<GenerationConfig<'a>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    tools: Vec<ApiTools<'a>>,
}

/// `{"functionDeclarations": [...]}`; all tools go into one entry.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ApiTools<'a> {
    function_declarations: Vec<FunctionDeclaration<'a>>,
}

/// The schema goes into `parametersJsonSchema`, which takes JSON Schema as
/// written (`parameters` takes the API's own OpenAPI-style schema subset).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FunctionDeclaration<'a> {
    name: &'a str,
    description: &'a str,
    parameters_json_schema: &'a serde_json::Value,
}

#[derive(Serialize)]
struct Content<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    role: Option<&'static str>,
    parts: Vec<Part<'a>>,
}

/// Borrows from the request; only the joined system instruction is owned.
#[derive(Serialize)]
#[serde(untagged)]
enum Part<'a> {
    Text {
        text: Cow<'a, str>,
    },
    #[serde(rename_all = "camelCase")]
    Inline {
        inline_data: InlineData<'a>,
    },
    /// A call the model made, sent back with the thought signature it came
    /// with (required for the first call of a step on models that think).
    #[serde(rename_all = "camelCase")]
    Call {
        function_call: FunctionCall<'a>,
        #[serde(skip_serializing_if = "Option::is_none")]
        thought_signature: Option<&'a str>,
    },
    #[serde(rename_all = "camelCase")]
    Response {
        function_response: FunctionResponse<'a>,
    },
}

#[derive(Serialize)]
struct FunctionCall<'a> {
    id: &'a str,
    name: &'a str,
    args: &'a serde_json::Map<String, serde_json::Value>,
}

/// The result is wrapped as `{"output": text}`, or `{"error": text}` for a
/// failed or refused call (the keys the API reference names for that).
#[derive(Serialize)]
struct FunctionResponse<'a> {
    id: &'a str,
    name: &'a str,
    response: serde_json::Value,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InlineData<'a> {
    mime_type: &'a str,
    data: &'a str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GenerationConfig<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    temperature: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    max_output_tokens: Option<u32>,
    /// `application/json` for JSON output.
    #[serde(skip_serializing_if = "Option::is_none")]
    response_mime_type: Option<&'static str>,
    /// JSON Schema of the answer, as written.
    #[serde(skip_serializing_if = "Option::is_none")]
    response_json_schema: Option<&'a serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thinking_config: Option<ThinkingConfig>,
}

/// Asks for summaries of the reasoning, which are left out by default.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ThinkingConfig {
    include_thoughts: bool,
}

/// The MIME type Gemini documents for an audio clip: MP3 is listed as
/// `audio/mp3`, not the registered `audio/mpeg`.
fn gemini_audio_type(mime_type: &str) -> &str {
    if mime_type == "audio/mpeg" {
        "audio/mp3"
    } else {
        mime_type
    }
}

/// Images and audio first (`inlineData`), then the text; an empty text part
/// is left out when attachments are present. An assistant turn ends with
/// one `functionCall` part per tool call (and has no empty text part).
fn parts_of(m: &ChatMessage) -> Result<Vec<Part<'_>>, ProviderError> {
    let images = m
        .images
        .iter()
        .map(|i| (i.mime_type.as_str(), i.data.as_str()));
    let audio = m
        .audio
        .iter()
        .map(|a| (gemini_audio_type(&a.mime_type), a.data.as_str()));
    let mut parts: Vec<Part<'_>> = images
        .chain(audio)
        .map(|(mime_type, data)| Part::Inline {
            inline_data: InlineData { mime_type, data },
        })
        .collect();
    if (parts.is_empty() && m.tool_calls.is_empty()) || !m.content.is_empty() {
        parts.push(Part::Text {
            text: Cow::Borrowed(&m.content),
        });
    }
    for call in &m.tool_calls {
        parts.push(Part::Call {
            function_call: FunctionCall {
                id: &call.id,
                name: &call.name,
                args: object_arguments(call, PROVIDER_NAME)?,
            },
            thought_signature: call.signature.as_deref(),
        });
    }
    Ok(parts)
}

/// The `functionResponse` part of the `tool` message at `index`.
fn response_part(messages: &[ChatMessage], index: usize) -> Part<'_> {
    let m = &messages[index];
    let key = if m.tool_error { "error" } else { "output" };
    Part::Response {
        function_response: FunctionResponse {
            id: m.tool_call_id.as_deref().unwrap_or_default(),
            name: crate::types::tool_name_for(messages, index).unwrap_or_default(),
            response: serde_json::json!({ key: m.content }),
        },
    }
}

/// System messages become `systemInstruction`; assistant turns use the role
/// `model`. The results of one step's tool calls go together into one
/// `user` content, which also takes a user message that follows them
/// directly.
fn build_body(request: &ChatRequest) -> Result<GenerateBody<'_>, ProviderError> {
    let mut system = Vec::new();
    let mut contents: Vec<Content<'_>> = Vec::new();
    // Whether the last content holds tool results and may take more parts.
    let mut results_open = false;
    // Tool results go in the order of their calls (`call_order`).
    for index in crate::types::call_order(&request.messages) {
        let m = &request.messages[index];
        if m.images
            .iter()
            .any(|i| !SUPPORTED_IMAGE_TYPES.contains(&i.mime_type.as_str()))
        {
            return Err(ProviderError::InvalidRequest(
                "Gemini does not accept GIF images; attach a PNG, JPEG or WebP image".into(),
            ));
        }
        match m.role {
            // Hoisted, so it does not separate results from the next turn.
            Role::System => {
                system.push(m.content.as_str());
                continue;
            }
            Role::Tool => {
                let part = response_part(&request.messages, index);
                match contents.last_mut() {
                    Some(last) if results_open => last.parts.push(part),
                    _ => contents.push(Content {
                        role: Some("user"),
                        parts: vec![part],
                    }),
                }
                results_open = true;
                continue;
            }
            Role::User if results_open => {
                if let Some(last) = contents.last_mut() {
                    last.parts.extend(parts_of(m)?);
                }
            }
            Role::User | Role::Assistant => contents.push(Content {
                role: Some(if m.role == Role::User {
                    "user"
                } else {
                    "model"
                }),
                parts: parts_of(m)?,
            }),
        }
        results_open = false;
    }
    if contents.is_empty() {
        return Err(ProviderError::InvalidRequest(
            "at least one user message is required besides system messages".into(),
        ));
    }
    let (response_mime_type, response_json_schema) = match &request.response_format {
        None => (None, None),
        Some(ResponseFormat::Json) => (Some("application/json"), None),
        Some(ResponseFormat::JsonSchema { schema, .. }) => (Some("application/json"), Some(schema)),
    };
    let generation_config = (request.temperature.is_some()
        || request.max_tokens.is_some()
        || response_mime_type.is_some()
        || request.think == Some(true))
    .then_some(GenerationConfig {
        temperature: request.temperature,
        max_output_tokens: request.output_limit(),
        response_mime_type,
        response_json_schema,
        thinking_config: (request.think == Some(true)).then_some(ThinkingConfig {
            include_thoughts: true,
        }),
    });
    Ok(GenerateBody {
        contents,
        system_instruction: (!system.is_empty()).then(|| Content {
            role: None,
            parts: vec![Part::Text {
                text: Cow::Owned(system.join("\n\n")),
            }],
        }),
        generation_config,
        tools: if request.tools.is_empty() {
            Vec::new()
        } else {
            vec![ApiTools {
                function_declarations: request
                    .tools
                    .iter()
                    .map(|t| FunctionDeclaration {
                        name: &t.name,
                        description: &t.description,
                        parameters_json_schema: &t.parameters,
                    })
                    .collect(),
            }]
        },
    })
}

/// Interprets streamed `GenerateContentResponse` chunks. Gemini has no end
/// sentinel: the last chunk carries `finishReason`, and the body ends
/// afterwards. `usageMetadata` is cumulative, so the latest value wins.
/// `functionCall` parts arrive complete and become [`ChatEvent::ToolCall`]s
/// with their thought signature, after the chunk's text.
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
}

impl SseHandler for ChunkHandler {
    fn on_event(&mut self, event: SseEvent) -> Result<Vec<ChatEvent>, ProviderError> {
        if event.data.trim().is_empty() {
            return Ok(Vec::new());
        }
        let chunk: Chunk = serde_json::from_str(&event.data).map_err(|e| {
            http::invalid_response(&self.provider, format!("bad stream chunk: {e}"))
        })?;
        if let Some(error) = chunk.error {
            return Err(ProviderError::Upstream {
                provider: self.provider.clone(),
                message: error
                    .message
                    .or(error.status)
                    .unwrap_or_else(|| "unknown error".into())
                    .chars()
                    .take(300)
                    .collect(),
            });
        }
        if let Some(reason) = chunk.prompt_feedback.and_then(|f| f.block_reason) {
            return Err(ProviderError::Upstream {
                provider: self.provider.clone(),
                message: format!("the prompt was blocked ({reason})"),
            });
        }
        if let Some(u) = chunk.usage_metadata {
            let completion = match (u.candidates_token_count, u.thoughts_token_count) {
                (None, None) => None,
                (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
            };
            self.usage = Some(Usage {
                prompt_tokens: u.prompt_token_count,
                completion_tokens: completion,
                cached_tokens: u.cached_content_token_count,
                reasoning_tokens: u.thoughts_token_count,
                ..Usage::default()
            });
        }
        let mut text = String::new();
        let mut reasoning = String::new();
        let mut calls = Vec::new();
        if let Some(candidate) = chunk.candidates.into_iter().next() {
            if let Some(content) = candidate.content {
                for part in content.parts {
                    if let Some(call) = part.function_call {
                        calls.push(self.tool_calls.complete(
                            call.id,
                            call.name,
                            call.args,
                            part.thought_signature,
                        )?);
                    } else if part.thought == Some(true) {
                        // Thought summaries are reasoning output, not the
                        // answer.
                        reasoning.push_str(&part.text.unwrap_or_default());
                    } else {
                        text.push_str(&part.text.unwrap_or_default());
                    }
                }
            }
            if let Some(reason) = candidate.finish_reason.filter(|r| !r.is_empty()) {
                self.finish_reason = Some(reason);
            }
        }
        let mut events = Vec::with_capacity(2);
        if !reasoning.is_empty() {
            events.push(ChatEvent::Reasoning { content: reasoning });
        }
        if !text.is_empty() {
            events.push(ChatEvent::Delta { content: text });
        }
        events.extend(calls.into_iter().map(ChatEvent::ToolCall));
        Ok(events)
    }

    fn on_end(&mut self) -> Result<Vec<ChatEvent>, ProviderError> {
        if self.finish_reason.is_some() {
            Ok(vec![ChatEvent::Done {
                finish_reason: self.finish_reason.take(),
                usage: self.usage.take(),
            }])
        } else {
            Ok(Vec::new())
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Chunk {
    #[serde(default)]
    candidates: Vec<Candidate>,
    usage_metadata: Option<UsageMetadata>,
    prompt_feedback: Option<PromptFeedback>,
    error: Option<ApiError>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    content: Option<CandidateContent>,
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct CandidateContent {
    #[serde(default)]
    parts: Vec<ResponsePart>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ResponsePart {
    text: Option<String>,
    thought: Option<bool>,
    function_call: Option<ResponseCall>,
    thought_signature: Option<String>,
}

#[derive(Deserialize)]
struct ResponseCall {
    id: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    args: serde_json::Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UsageMetadata {
    prompt_token_count: Option<u64>,
    candidates_token_count: Option<u64>,
    thoughts_token_count: Option<u64>,
    cached_content_token_count: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptFeedback {
    block_reason: Option<String>,
}

#[derive(Deserialize)]
struct ApiError {
    message: Option<String>,
    status: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelsPage {
    #[serde(default)]
    models: Vec<ApiModel>,
    next_page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiModel {
    name: String,
    display_name: Option<String>,
    input_token_limit: Option<u64>,
    output_token_limit: Option<u64>,
    #[serde(default)]
    supported_generation_methods: Vec<String>,
    thinking: Option<bool>,
}

impl ApiModel {
    fn can_generate_content(&self) -> bool {
        self.supported_generation_methods
            .iter()
            .any(|m| m == "generateContent")
    }
}

impl From<ApiModel> for ModelInfo {
    fn from(m: ApiModel) -> Self {
        let id = m.name.strip_prefix("models/").unwrap_or(&m.name).to_owned();
        let limit = |n: Option<u64>| n.and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0);
        let display_name = m
            .display_name
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| id.clone());
        ModelInfo {
            id,
            display_name,
            size_bytes: None,
            family: None,
            parameter_size: None,
            quantization: None,
            capabilities: ModelCapabilities {
                reasoning: m.thinking,
                context_window: limit(m.input_token_limit),
                max_output_tokens: limit(m.output_token_limit),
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

    fn feed(h: &mut ChunkHandler, data: &str) -> Result<Vec<ChatEvent>, ProviderError> {
        h.on_event(SseEvent {
            data: data.into(),
            ..SseEvent::default()
        })
    }

    #[test]
    fn builds_system_instruction_and_model_role() {
        let r = ChatRequest {
            model: "m".into(),
            messages: vec![
                ChatMessage::new(Role::System, "Be brief."),
                ChatMessage::new(Role::User, "Hi"),
                ChatMessage::new(Role::Assistant, "Hello"),
                ChatMessage::new(Role::User, "Bye"),
            ],
            temperature: Some(0.5),
            max_tokens: Some(100),
            think: None,
            ..ChatRequest::default()
        };
        let json = serde_json::to_value(build_body(&r).unwrap()).unwrap();
        assert_eq!(json["systemInstruction"]["parts"][0]["text"], "Be brief.");
        assert!(json["systemInstruction"].get("role").is_none());
        assert_eq!(json["contents"][0]["role"], "user");
        assert_eq!(json["contents"][1]["role"], "model");
        assert_eq!(json["contents"][2]["parts"][0]["text"], "Bye");
        assert_eq!(json["generationConfig"]["temperature"], 0.5);
        assert_eq!(json["generationConfig"]["maxOutputTokens"], 100);
    }

    #[test]
    fn a_short_reply_without_reasoning_leaves_room_for_unasked_reasoning() {
        let r = ChatRequest {
            model: "m".into(),
            messages: vec![ChatMessage::new(Role::User, "Title?")],
            max_tokens: Some(24),
            think: Some(false),
            ..ChatRequest::default()
        };
        let json = serde_json::to_value(build_body(&r).unwrap()).unwrap();
        assert_eq!(json["generationConfig"]["maxOutputTokens"], 24 + 2048);
        assert!(json["generationConfig"].get("thinkingConfig").is_none());
    }

    #[test]
    fn omits_generation_config_when_unset() {
        let r = ChatRequest {
            model: "m".into(),
            messages: vec![ChatMessage::new(Role::User, "Hi")],
            temperature: None,
            max_tokens: None,
            think: None,
            ..ChatRequest::default()
        };
        let json = serde_json::to_value(build_body(&r).unwrap()).unwrap();
        assert!(json.get("generationConfig").is_none());
        assert!(json.get("systemInstruction").is_none());
    }

    #[test]
    fn stream_url_encodes_the_model_and_carries_no_key() {
        let p = GeminiProvider::new(DEFAULT_BASE_URL, Some("AIza-secret".into())).unwrap();
        assert_eq!(
            p.stream_url("gemini-x").as_str(),
            "https://generativelanguage.googleapis.com/v1beta/models/gemini-x:streamGenerateContent?alt=sse"
        );
        assert!(!p.stream_url("a/b?c").as_str().contains("a/b?c"));
        assert!(!p.stream_url("m").as_str().contains("secret"));
    }

    #[test]
    fn handler_collects_text_usage_and_finish() {
        let mut h = ChunkHandler::new("G");
        assert_eq!(
            feed(&mut h, r#"{"candidates":[{"content":{"role":"model","parts":[{"text":"Hel"}]},"index":0}],"usageMetadata":{"promptTokenCount":5,"totalTokenCount":5}}"#).unwrap(),
            vec![ChatEvent::Delta { content: "Hel".into() }]
        );
        assert_eq!(
            feed(&mut h, r#"{"candidates":[{"content":{"parts":[{"text":"lo"},{"text":"!"}]},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":5,"candidatesTokenCount":3,"thoughtsTokenCount":4,"cachedContentTokenCount":2,"totalTokenCount":12}}"#).unwrap(),
            vec![ChatEvent::Delta { content: "lo!".into() }]
        );
        assert_eq!(
            h.on_end().unwrap(),
            vec![ChatEvent::Done {
                finish_reason: Some("STOP".into()),
                usage: Some(Usage {
                    prompt_tokens: Some(5),
                    completion_tokens: Some(7),
                    cached_tokens: Some(2),
                    reasoning_tokens: Some(4),
                    ..Usage::default()
                })
            }]
        );
    }

    #[test]
    fn thought_parts_become_reasoning_not_answer() {
        let mut h = ChunkHandler::new("G");
        let out = feed(
            &mut h,
            r#"{"candidates":[{"content":{"parts":[{"text":"thinking...","thought":true},{"text":"answer"}]}}]}"#,
        )
        .unwrap();
        assert_eq!(
            out,
            vec![
                ChatEvent::Reasoning {
                    content: "thinking...".into()
                },
                ChatEvent::Delta {
                    content: "answer".into()
                }
            ]
        );
        // A chunk with only a thought yields only reasoning.
        let out = feed(
            &mut h,
            r#"{"candidates":[{"content":{"parts":[{"text":"more","thought":true}]}}]}"#,
        )
        .unwrap();
        assert_eq!(
            out,
            vec![ChatEvent::Reasoning {
                content: "more".into()
            }]
        );
    }

    #[test]
    fn blocked_prompts_and_error_chunks_are_upstream_errors() {
        let mut h = ChunkHandler::new("G");
        let blocked = feed(&mut h, r#"{"promptFeedback":{"blockReason":"SAFETY"}}"#).unwrap_err();
        assert_eq!(blocked.code(), "upstream");
        assert!(blocked.to_string().contains("SAFETY"));
        let err = feed(
            &mut h,
            r#"{"error":{"code":503,"message":"overloaded","status":"UNAVAILABLE"}}"#,
        )
        .unwrap_err();
        assert!(err.to_string().contains("overloaded"));
    }

    #[test]
    fn end_without_finish_reason_is_truncation() {
        let mut h = ChunkHandler::new("G");
        feed(
            &mut h,
            r#"{"candidates":[{"content":{"parts":[{"text":"x"}]}}]}"#,
        )
        .unwrap();
        assert!(h.on_end().unwrap().is_empty());
    }

    #[test]
    fn model_mapping_strips_the_prefix_and_reads_limits() {
        let m: ApiModel = serde_json::from_str(
            r#"{"name":"models/gemini-x","displayName":"Gemini X","inputTokenLimit":1048576,
                "outputTokenLimit":65536,"supportedGenerationMethods":["generateContent","countTokens"],
                "thinking":true}"#,
        )
        .unwrap();
        assert!(m.can_generate_content());
        let info = ModelInfo::from(m);
        assert_eq!(info.id, "gemini-x");
        assert_eq!(info.display_name, "Gemini X");
        assert_eq!(info.capabilities.context_window, Some(1_048_576));
        assert_eq!(info.capabilities.max_output_tokens, Some(65_536));
        assert_eq!(info.capabilities.reasoning, Some(true));
        assert_eq!(info.capabilities.vision, None);
    }
}
