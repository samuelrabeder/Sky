//! HTTP-level tests for tools, tool results, structured output and audio
//! input (ADR 0010) across the four protocol clients: how a request is
//! mapped onto each protocol, how streamed tool calls are parsed, and which
//! requests are refused before any traffic.

use std::time::Duration;

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use futures_util::StreamExt;
use serde_json::{json, Value};
use sky_providers::anthropic::AnthropicProvider;
use sky_providers::gemini::GeminiProvider;
use sky_providers::ollama::OllamaProvider;
use sky_providers::openai_compat::{OpenAiCompatConfig, OpenAiCompatProvider};
use sky_providers::{
    AudioAttachment, ChatEvent, ChatMessage, ChatRequest, Provider, ProviderError, ProviderKind,
    ResponseFormat, RetryPolicy, Role, ToolCall, ToolDefinition,
};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn no_retry() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 1,
        base_delay: Duration::from_millis(1),
        max_delay: Duration::from_millis(1),
    }
}

fn openai(server: &MockServer) -> OpenAiCompatProvider {
    OpenAiCompatProvider::new(OpenAiCompatConfig {
        id: "test".into(),
        name: "Test AI".into(),
        kind: ProviderKind::Remote,
        base_url: format!("{}/v1", server.uri()),
        api_key: Some("sk-test".into()),
        requires_api_key: true,
        https_unless_loopback: true,
        dialect: sky_providers::Dialect::Generic,
    })
    .unwrap()
    .with_retry_policy(no_retry())
}

fn ollama(server: &MockServer) -> OllamaProvider {
    OllamaProvider::new(&server.uri())
        .unwrap()
        .with_retry_policy(no_retry())
}

fn anthropic(server: &MockServer) -> AnthropicProvider {
    AnthropicProvider::new(
        &format!("{}/v1", server.uri()),
        Some(concat!("sk", "-ant-test").into()),
    )
    .unwrap()
    .with_retry_policy(no_retry())
}

fn gemini(server: &MockServer) -> GeminiProvider {
    GeminiProvider::new(
        &format!("{}/v1beta", server.uri()),
        Some("AIza-test".into()),
    )
    .unwrap()
    .with_retry_policy(no_retry())
}

fn weather_tool() -> ToolDefinition {
    ToolDefinition {
        name: "get_weather".into(),
        description: "Current weather of a city.".into(),
        parameters: json!({
            "type": "object",
            "properties": {"city": {"type": "string"}},
            "required": ["city"],
            "additionalProperties": false
        }),
    }
}

fn call(id: &str, city: &str) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: "get_weather".into(),
        arguments: json!({ "city": city }),
        signature: None,
    }
}

/// A finished tool step: two calls, one result, one failure, then the
/// user's next question.
fn tool_history() -> ChatRequest {
    let mut first = call("call_a", "Paris");
    first.signature = Some("sig-A".into());
    ChatRequest {
        model: "m".into(),
        messages: vec![
            ChatMessage::new(Role::System, "Be brief."),
            ChatMessage::new(Role::User, "Weather in Paris and Rome?"),
            ChatMessage::assistant_tool_calls("", vec![first, call("call_b", "Rome")]),
            ChatMessage::tool_result("call_a", "18 C, sunny"),
            ChatMessage::tool_error("call_b", "weather service unavailable"),
            ChatMessage::new(Role::User, "Thanks. And tomorrow?"),
        ],
        tools: vec![weather_tool()],
        ..ChatRequest::default()
    }
}

fn schema_format() -> ResponseFormat {
    ResponseFormat::JsonSchema {
        name: "answer".into(),
        schema: json!({"type": "object", "properties": {"ok": {"type": "boolean"}}}),
        strict: true,
    }
}

fn wav() -> AudioAttachment {
    AudioAttachment {
        mime_type: "audio/wav".into(),
        data: STANDARD.encode(b"RIFF\x24\0\0\0WAVEfmt "),
    }
}

fn ogg() -> AudioAttachment {
    AudioAttachment {
        mime_type: "audio/ogg".into(),
        data: STANDARD.encode(b"OggS\0\x02"),
    }
}

fn audio_request(clip: AudioAttachment) -> ChatRequest {
    let mut m = ChatMessage::new(Role::User, "Transcribe this.");
    m.audio = vec![clip];
    ChatRequest {
        model: "m".into(),
        messages: vec![m],
        ..ChatRequest::default()
    }
}

fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "text/event-stream")
}

fn ndjson(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "application/x-ndjson")
}

async fn mount(server: &MockServer, route: &str, response: ResponseTemplate) {
    Mock::given(method("POST"))
        .and(path(route))
        .respond_with(response)
        .mount(server)
        .await;
}

async fn sent_body(server: &MockServer) -> Value {
    let mut requests = server.received_requests().await.unwrap();
    // The Ollama provider asks where a model runs before it sends a chat.
    requests.retain(|r| r.url.path() != "/api/show");
    assert_eq!(requests.len(), 1, "exactly one chat request");
    serde_json::from_slice(&requests[0].body).unwrap()
}

async fn nothing_sent(server: &MockServer) -> bool {
    server.received_requests().await.unwrap().is_empty()
}

async fn events(p: &dyn Provider, request: ChatRequest) -> Result<Vec<ChatEvent>, ProviderError> {
    p.chat(request)
        .await?
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect()
}

fn tool_calls(events: &[ChatEvent]) -> Vec<ToolCall> {
    events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::ToolCall(c) => Some(c.clone()),
            _ => None,
        })
        .collect()
}

// ----- OpenAI-compatible -----

const OPENAI_DONE: &str = concat!(
    "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
    "data: [DONE]\n\n",
);

#[tokio::test]
async fn openai_maps_tools_tool_history_and_schema_output() {
    let server = MockServer::start().await;
    mount(&server, "/v1/chat/completions", sse(OPENAI_DONE)).await;
    let mut request = tool_history();
    request.response_format = Some(schema_format());
    events(&openai(&server), request).await.unwrap();
    let body = sent_body(&server).await;
    assert_eq!(
        body["tools"],
        json!([{"type": "function", "function": {
            "name": "get_weather",
            "description": "Current weather of a city.",
            "parameters": weather_tool().parameters
        }}])
    );
    assert_eq!(
        body["response_format"],
        json!({"type": "json_schema", "json_schema": {
            "name": "answer",
            "schema": {"type": "object", "properties": {"ok": {"type": "boolean"}}},
            "strict": true
        }})
    );
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 6);
    // An assistant turn of tool calls alone has `content: null`; arguments
    // travel as JSON text.
    assert_eq!(
        messages[2],
        json!({"role": "assistant", "content": null, "tool_calls": [
            {"id": "call_a", "type": "function",
             "function": {"name": "get_weather", "arguments": "{\"city\":\"Paris\"}"}},
            {"id": "call_b", "type": "function",
             "function": {"name": "get_weather", "arguments": "{\"city\":\"Rome\"}"}}
        ]})
    );
    assert_eq!(
        messages[3],
        json!({"role": "tool", "content": "18 C, sunny", "tool_call_id": "call_a"})
    );
    // The protocol has no error flag: the text carries the failure.
    assert_eq!(
        messages[4],
        json!({"role": "tool", "content": "weather service unavailable", "tool_call_id": "call_b"})
    );
    assert_eq!(
        messages[5],
        json!({"role": "user", "content": "Thanks. And tomorrow?"})
    );
}

#[tokio::test]
async fn openai_plain_json_output_and_unparsed_arguments_round_trip() {
    let server = MockServer::start().await;
    mount(&server, "/v1/chat/completions", sse(OPENAI_DONE)).await;
    let mut request = tool_history();
    request.response_format = Some(ResponseFormat::Json);
    // Arguments the model produced as broken JSON go back verbatim.
    request.messages[2].tool_calls[1].arguments = json!("{\"city\": \"Ro");
    events(&openai(&server), request).await.unwrap();
    let body = sent_body(&server).await;
    assert_eq!(body["response_format"], json!({"type": "json_object"}));
    assert_eq!(
        body["messages"][2]["tool_calls"][1]["function"]["arguments"],
        "{\"city\": \"Ro"
    );
}

#[tokio::test]
async fn openai_parses_streamed_tool_calls_by_index() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\",\"content\":null,\"tool_calls\":[{\"index\":0,\"id\":\"call_x\",\"type\":\"function\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"{\\\"ci\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"call_y\",\"type\":\"function\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"{\\\"city\\\":\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"ty\\\":\\\"Paris\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":1,\"function\":{\"arguments\":\"\\\"Rome\\\"}\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: {\"choices\":[],\"usage\":{\"prompt_tokens\":20,\"completion_tokens\":9}}\n\n",
        "data: [DONE]\n\n",
    );
    mount(&server, "/v1/chat/completions", sse(body)).await;
    let mut request = tool_history();
    request.messages.truncate(2);
    let out = events(&openai(&server), request).await.unwrap();
    assert_eq!(
        tool_calls(&out),
        vec![call("call_x", "Paris"), call("call_y", "Rome")]
    );
    // Tool calls come before `Done`, which keeps the finish reason.
    assert!(matches!(out[0], ChatEvent::ToolCall(_)));
    assert!(matches!(
        out.last(),
        Some(ChatEvent::Done { finish_reason: Some(r), .. }) if r == "tool_calls"
    ));
    assert_eq!(out.len(), 3);
}

#[tokio::test]
async fn openai_keeps_unparsable_streamed_arguments_as_text() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c\",\"function\":{\"name\":\"get_weather\",\"arguments\":\"{oops\"}}]}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    mount(&server, "/v1/chat/completions", sse(body)).await;
    let out = events(&openai(&server), audio_request(wav()))
        .await
        .unwrap();
    assert_eq!(tool_calls(&out)[0].arguments, json!("{oops"));
}

#[tokio::test]
async fn openai_sends_wav_and_mp3_as_input_audio_and_refuses_other_types() {
    let server = MockServer::start().await;
    mount(&server, "/v1/chat/completions", sse(OPENAI_DONE)).await;
    events(&openai(&server), audio_request(wav()))
        .await
        .unwrap();
    let body = sent_body(&server).await;
    assert_eq!(
        body["messages"][0]["content"],
        json!([
            {"type": "text", "text": "Transcribe this."},
            {"type": "input_audio", "input_audio": {"data": wav().data, "format": "wav"}}
        ])
    );

    let server = MockServer::start().await;
    let err = events(&openai(&server), audio_request(ogg()))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "unsupported");
    assert!(err.to_string().contains("audio/ogg"), "{err}");
    assert!(nothing_sent(&server).await);
}

#[tokio::test]
async fn too_many_streamed_tool_calls_are_an_invalid_response() {
    let server = MockServer::start().await;
    let mut body = String::new();
    for i in 0..=sky_providers::MAX_TOOL_CALLS_PER_MESSAGE {
        body.push_str(&format!(
            "data: {{\"choices\":[{{\"delta\":{{\"tool_calls\":[{{\"index\":{i},\"function\":{{\"name\":\"f\",\"arguments\":\"{{}}\"}}}}]}}}}]}}\n\n"
        ));
    }
    body.push_str("data: [DONE]\n\n");
    mount(&server, "/v1/chat/completions", sse(&body)).await;
    let err = events(&openai(&server), audio_request(wav()))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "invalidResponse");
}

// ----- Ollama -----

const OLLAMA_DONE: &str = "{\"message\":{\"role\":\"assistant\",\"content\":\"ok\"},\"done\":true,\"done_reason\":\"stop\"}\n";

#[tokio::test]
async fn ollama_maps_tools_tool_history_and_schema_format() {
    let server = MockServer::start().await;
    mount(&server, "/api/chat", ndjson(OLLAMA_DONE)).await;
    let mut request = tool_history();
    request.response_format = Some(schema_format());
    events(&ollama(&server), request).await.unwrap();
    let body = sent_body(&server).await;
    assert_eq!(
        body["tools"],
        json!([{"type": "function", "function": {
            "name": "get_weather",
            "description": "Current weather of a city.",
            "parameters": weather_tool().parameters
        }}])
    );
    assert_eq!(
        body["format"],
        json!({"type": "object", "properties": {"ok": {"type": "boolean"}}})
    );
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        messages[2],
        json!({"role": "assistant", "content": "", "tool_calls": [
            {"type": "function", "function": {"name": "get_weather", "arguments": {"city": "Paris"}}},
            {"type": "function", "function": {"name": "get_weather", "arguments": {"city": "Rome"}}}
        ]})
    );
    // Results name their tool; the protocol has no call id.
    assert_eq!(
        messages[3],
        json!({"role": "tool", "content": "18 C, sunny", "tool_name": "get_weather"})
    );
    assert_eq!(messages[4]["tool_name"], "get_weather");
    assert_eq!(
        messages[5],
        json!({"role": "user", "content": "Thanks. And tomorrow?"})
    );
}

#[tokio::test]
async fn ollama_plain_json_format_is_the_string_json() {
    let server = MockServer::start().await;
    mount(&server, "/api/chat", ndjson(OLLAMA_DONE)).await;
    let mut request = audio_request(wav());
    request.messages[0].audio.clear();
    request.response_format = Some(ResponseFormat::Json);
    events(&ollama(&server), request).await.unwrap();
    assert_eq!(sent_body(&server).await["format"], "json");
}

#[tokio::test]
async fn ollama_parses_complete_tool_calls_and_numbers_them() {
    let server = MockServer::start().await;
    let body = concat!(
        "{\"message\":{\"role\":\"assistant\",\"content\":\"\",\"tool_calls\":[",
        "{\"function\":{\"name\":\"get_weather\",\"arguments\":{\"city\":\"Paris\"}}},",
        "{\"function\":{\"index\":1,\"name\":\"get_weather\",\"arguments\":{\"city\":\"Rome\"}}}",
        "]},\"done\":false}\n",
        "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true,\"done_reason\":\"stop\",\"eval_count\":4}\n",
    );
    mount(&server, "/api/chat", ndjson(body)).await;
    let out = events(&ollama(&server), tool_history()).await.unwrap();
    assert_eq!(
        tool_calls(&out),
        vec![call("call_1", "Paris"), call("call_2", "Rome")]
    );
    assert!(matches!(out.last(), Some(ChatEvent::Done { .. })));
}

#[tokio::test]
async fn ollama_refuses_audio_and_unparsed_arguments_before_sending() {
    let server = MockServer::start().await;
    let err = events(&ollama(&server), audio_request(wav()))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "unsupported");
    let mut request = tool_history();
    request.messages[2].tool_calls[0].arguments = json!("{broken");
    let err = events(&ollama(&server), request).await.unwrap_err();
    assert_eq!(err.code(), "invalidRequest");
    assert!(err.to_string().contains("call_a"), "{err}");
    assert!(nothing_sent(&server).await);
}

// ----- Anthropic -----

const ANTHROPIC_DONE: &str = concat!(
    "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5}}}\n\n",
    "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
);

#[tokio::test]
async fn anthropic_maps_tools_tool_blocks_and_schema_output() {
    let server = MockServer::start().await;
    mount(&server, "/v1/messages", sse(ANTHROPIC_DONE)).await;
    let mut request = tool_history();
    request.messages[2].content = "Checking.".into();
    request.response_format = Some(schema_format());
    events(&anthropic(&server), request).await.unwrap();
    let body = sent_body(&server).await;
    assert_eq!(
        body["tools"],
        json!([{"name": "get_weather", "description": "Current weather of a city.",
                "input_schema": weather_tool().parameters}])
    );
    assert_eq!(
        body["output_config"],
        json!({"format": {"type": "json_schema",
                          "schema": {"type": "object", "properties": {"ok": {"type": "boolean"}}}}})
    );
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3, "{messages:?}");
    assert_eq!(
        messages[1],
        json!({"role": "assistant", "content": [
            {"type": "text", "text": "Checking."},
            {"type": "tool_use", "id": "call_a", "name": "get_weather", "input": {"city": "Paris"}},
            {"type": "tool_use", "id": "call_b", "name": "get_weather", "input": {"city": "Rome"}}
        ]})
    );
    // Both results and the next question share one user message, results
    // first; the failure carries `is_error`.
    assert_eq!(
        messages[2],
        json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "call_a", "content": "18 C, sunny"},
            {"type": "tool_result", "tool_use_id": "call_b",
             "content": "weather service unavailable", "is_error": true},
            {"type": "text", "text": "Thanks. And tomorrow?"}
        ]})
    );
}

#[tokio::test]
async fn anthropic_parses_streamed_tool_use_blocks() {
    let server = MockServer::start().await;
    let body = concat!(
        "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":30,\"output_tokens\":1}}}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Let me check.\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_01\",\"name\":\"get_weather\",\"input\":{}}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"city\\\": \\\"Pa\"}}\n\n",
        "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"ris\\\"}\"}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n",
        "event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":2,\"content_block\":{\"type\":\"tool_use\",\"id\":\"toolu_02\",\"name\":\"get_weather\",\"input\":{}}}\n\n",
        "event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":2}\n\n",
        "event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"tool_use\"},\"usage\":{\"output_tokens\":40}}\n\n",
        "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
    );
    mount(&server, "/v1/messages", sse(body)).await;
    let mut request = tool_history();
    request.messages.truncate(2);
    let out = events(&anthropic(&server), request).await.unwrap();
    assert_eq!(
        out[0],
        ChatEvent::Delta {
            content: "Let me check.".into()
        }
    );
    assert_eq!(out[1], ChatEvent::ToolCall(call("toolu_01", "Paris")));
    // A tool without input arguments gets an empty object.
    let ChatEvent::ToolCall(empty) = &out[2] else {
        panic!("{out:?}")
    };
    assert_eq!(
        (empty.id.as_str(), &empty.arguments),
        ("toolu_02", &json!({}))
    );
    assert!(matches!(
        &out[3],
        ChatEvent::Done { finish_reason: Some(r), .. } if r == "tool_use"
    ));
}

#[tokio::test]
async fn anthropic_refuses_plain_json_and_audio_before_sending() {
    let server = MockServer::start().await;
    let mut request = tool_history();
    request.response_format = Some(ResponseFormat::Json);
    let err = events(&anthropic(&server), request).await.unwrap_err();
    assert_eq!(err.code(), "unsupported");
    let err = events(&anthropic(&server), audio_request(wav()))
        .await
        .unwrap_err();
    assert_eq!(err.code(), "unsupported");
    assert!(nothing_sent(&server).await);
}

// ----- Gemini -----

const GEMINI_DONE: &str = "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"ok\"}],\"role\":\"model\"},\"finishReason\":\"STOP\"}]}\n\n";

#[tokio::test]
async fn gemini_maps_declarations_calls_responses_and_schema_output() {
    let server = MockServer::start().await;
    mount(
        &server,
        "/v1beta/models/m:streamGenerateContent",
        sse(GEMINI_DONE),
    )
    .await;
    let mut request = tool_history();
    request.response_format = Some(schema_format());
    events(&gemini(&server), request).await.unwrap();
    let body = sent_body(&server).await;
    assert_eq!(
        body["tools"],
        json!([{"functionDeclarations": [{
            "name": "get_weather",
            "description": "Current weather of a city.",
            "parametersJsonSchema": weather_tool().parameters
        }]}])
    );
    assert_eq!(
        body["generationConfig"],
        json!({"responseMimeType": "application/json",
               "responseJsonSchema": {"type": "object", "properties": {"ok": {"type": "boolean"}}}})
    );
    let contents = body["contents"].as_array().unwrap();
    assert_eq!(contents.len(), 3, "{contents:?}");
    // The signature goes back on the part it came with; no empty text part.
    assert_eq!(
        contents[1],
        json!({"role": "model", "parts": [
            {"functionCall": {"id": "call_a", "name": "get_weather", "args": {"city": "Paris"}},
             "thoughtSignature": "sig-A"},
            {"functionCall": {"id": "call_b", "name": "get_weather", "args": {"city": "Rome"}}}
        ]})
    );
    assert_eq!(
        contents[2],
        json!({"role": "user", "parts": [
            {"functionResponse": {"id": "call_a", "name": "get_weather",
                                  "response": {"output": "18 C, sunny"}}},
            {"functionResponse": {"id": "call_b", "name": "get_weather",
                                  "response": {"error": "weather service unavailable"}}},
            {"text": "Thanks. And tomorrow?"}
        ]})
    );
}

#[tokio::test]
async fn gemini_sends_audio_inline_and_plain_json_as_a_mime_type() {
    let server = MockServer::start().await;
    mount(
        &server,
        "/v1beta/models/m:streamGenerateContent",
        sse(GEMINI_DONE),
    )
    .await;
    let mut request = audio_request(ogg());
    request.response_format = Some(ResponseFormat::Json);
    events(&gemini(&server), request).await.unwrap();
    let body = sent_body(&server).await;
    assert_eq!(
        body["contents"][0]["parts"],
        json!([
            {"inlineData": {"mimeType": "audio/ogg", "data": ogg().data}},
            {"text": "Transcribe this."}
        ])
    );
    assert_eq!(
        body["generationConfig"],
        json!({"responseMimeType": "application/json"})
    );
}

#[tokio::test]
async fn gemini_parses_function_call_parts_with_signatures() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[",
        "{\"text\":\"Checking.\"},",
        "{\"functionCall\":{\"id\":\"fc-1\",\"name\":\"get_weather\",\"args\":{\"city\":\"Paris\"}},\"thoughtSignature\":\"sig-1\"},",
        "{\"functionCall\":{\"name\":\"get_weather\",\"args\":{\"city\":\"Rome\"}}}",
        "]}}]}\n\n",
        "data: {\"candidates\":[{\"content\":{\"role\":\"model\",\"parts\":[{\"text\":\"\"}]},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":8,\"candidatesTokenCount\":6}}\n\n",
    );
    mount(&server, "/v1beta/models/m:streamGenerateContent", sse(body)).await;
    let mut request = tool_history();
    request.messages.truncate(2);
    let out = events(&gemini(&server), request).await.unwrap();
    assert_eq!(
        out[0],
        ChatEvent::Delta {
            content: "Checking.".into()
        }
    );
    let mut first = call("fc-1", "Paris");
    first.signature = Some("sig-1".into());
    assert_eq!(tool_calls(&out), vec![first, call("call_2", "Rome")]);
    assert!(matches!(out.last(), Some(ChatEvent::Done { .. })));
}

// ----- shared -----

#[tokio::test]
async fn streamed_tool_calls_serialize_with_a_type_tag() {
    let event = ChatEvent::ToolCall(call("c1", "Oslo"));
    assert_eq!(
        serde_json::to_value(&event).unwrap(),
        json!({"type": "toolCall", "id": "c1", "name": "get_weather", "arguments": {"city": "Oslo"}})
    );
}

#[tokio::test]
async fn every_provider_refuses_unanswered_tool_calls_before_sending() {
    let server = MockServer::start().await;
    let mut request = tool_history();
    request.messages.remove(4);
    let providers: Vec<Box<dyn Provider>> = vec![
        Box::new(openai(&server)),
        Box::new(ollama(&server)),
        Box::new(anthropic(&server)),
        Box::new(gemini(&server)),
    ];
    for p in &providers {
        let err = events(p.as_ref(), request.clone()).await.unwrap_err();
        assert_eq!(err.code(), "invalidRequest", "{}", p.info().id);
    }
    assert!(nothing_sent(&server).await);
}

#[tokio::test]
async fn hoisted_system_messages_do_not_split_results_from_the_next_question() {
    let mut request = tool_history();
    request
        .messages
        .insert(5, ChatMessage::new(Role::System, "Answer in English."));

    let server = MockServer::start().await;
    mount(&server, "/v1/messages", sse(ANTHROPIC_DONE)).await;
    events(&anthropic(&server), request.clone()).await.unwrap();
    let body = sent_body(&server).await;
    assert_eq!(body["system"], "Be brief.\n\nAnswer in English.");
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[2]["content"].as_array().unwrap().len(), 3);

    let server = MockServer::start().await;
    mount(
        &server,
        "/v1beta/models/m:streamGenerateContent",
        sse(GEMINI_DONE),
    )
    .await;
    events(&gemini(&server), request).await.unwrap();
    let body = sent_body(&server).await;
    let contents = body["contents"].as_array().unwrap();
    assert_eq!(contents.len(), 3);
    assert_eq!(contents[2]["parts"].as_array().unwrap().len(), 3);
}

/// [`tool_history`] with the two results in the opposite order of the calls.
fn swapped_results() -> ChatRequest {
    let mut request = tool_history();
    request.messages.swap(3, 4);
    request
}

#[tokio::test]
async fn gemini_and_ollama_send_tool_results_in_call_order() {
    let server = MockServer::start().await;
    mount(
        &server,
        "/v1beta/models/m:streamGenerateContent",
        sse(GEMINI_DONE),
    )
    .await;
    events(&gemini(&server), swapped_results()).await.unwrap();
    let body = sent_body(&server).await;
    let parts = body["contents"][2]["parts"].as_array().unwrap();
    assert_eq!(parts[0]["functionResponse"]["id"], "call_a");
    assert_eq!(parts[1]["functionResponse"]["id"], "call_b");
    assert_eq!(parts[2]["text"], "Thanks. And tomorrow?");

    // Ollama has no call ids: position is the only link to the call.
    let server = MockServer::start().await;
    mount(&server, "/api/chat", ndjson(OLLAMA_DONE)).await;
    events(&ollama(&server), swapped_results()).await.unwrap();
    let body = sent_body(&server).await;
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages[3]["content"], "18 C, sunny");
    assert_eq!(messages[4]["content"], "weather service unavailable");
    assert_eq!(messages[5]["role"], "user");
}

#[tokio::test]
async fn gemini_sends_mpeg_audio_as_mp3() {
    let server = MockServer::start().await;
    mount(
        &server,
        "/v1beta/models/m:streamGenerateContent",
        sse(GEMINI_DONE),
    )
    .await;
    let clip = AudioAttachment {
        mime_type: "audio/mpeg".into(),
        data: STANDARD.encode(b"ID3\x04\0\0\0\0\0\0"),
    };
    events(&gemini(&server), audio_request(clip.clone()))
        .await
        .unwrap();
    let body = sent_body(&server).await;
    assert_eq!(
        body["contents"][0]["parts"][0],
        json!({"inlineData": {"mimeType": "audio/mp3", "data": clip.data}})
    );
}

#[tokio::test]
async fn anthropic_replaces_tool_ids_it_would_refuse_consistently() {
    let server = MockServer::start().await;
    mount(&server, "/v1/messages", sse(ANTHROPIC_DONE)).await;
    let mut request = tool_history();
    // Ids another provider produced; `sky_call_1` is already taken.
    request.messages[2].tool_calls[0].id = "functions.get_weather:0".into();
    request.messages[2].tool_calls[1].id = "sky_call_1".into();
    request.messages[3].tool_call_id = Some("functions.get_weather:0".into());
    request.messages[4].tool_call_id = Some("sky_call_1".into());
    request.messages.swap(3, 4);
    events(&anthropic(&server), request).await.unwrap();
    let body = sent_body(&server).await;
    let messages = body["messages"].as_array().unwrap();
    let uses = messages[1]["content"].as_array().unwrap();
    assert_eq!(uses[0]["id"], "sky_call_2");
    assert_eq!(uses[1]["id"], "sky_call_1");
    let results = messages[2]["content"].as_array().unwrap();
    assert_eq!(results[0]["tool_use_id"], "sky_call_1");
    assert_eq!(results[0]["is_error"], true);
    assert_eq!(results[1]["tool_use_id"], "sky_call_2");
    assert_eq!(results[1]["content"], "18 C, sunny");
}
