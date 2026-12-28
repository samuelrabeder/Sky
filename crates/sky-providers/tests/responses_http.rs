//! OpenAI's Responses API. The events follow OpenAI's published types; the
//! last test runs against a real server that speaks the same protocol:
//!
//! ```sh
//! SKY_RESPONSES_LIVE_URL=http://127.0.0.1:11434/v1 SKY_OLLAMA_LIVE_MODEL=<model with tools> \
//!     cargo test -p sky-providers --test responses_http
//! ```

use futures_util::StreamExt;
use serde_json::{json, Value};
use sky_providers::openai_compat::{OpenAiCompatConfig, OpenAiCompatProvider};
use sky_providers::{
    AudioAttachment, ChatEvent, ChatMessage, ChatRequest, Dialect, ImageAttachment, Provider,
    ProviderError, ProviderKind, ResponseFormat, Role, ToolCall, ToolDefinition, Usage,
};
use wiremock::matchers::{header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn provider(base_url: String) -> OpenAiCompatProvider {
    OpenAiCompatProvider::new(OpenAiCompatConfig {
        id: "openai".into(),
        name: "OpenAI".into(),
        kind: ProviderKind::Remote,
        base_url,
        api_key: Some("sk-test".into()),
        requires_api_key: true,
        https_unless_loopback: true,
        dialect: Dialect::OpenAi,
    })
    .unwrap()
}

fn request(messages: Vec<ChatMessage>) -> ChatRequest {
    ChatRequest {
        model: "m".into(),
        messages,
        ..ChatRequest::default()
    }
}

fn weather() -> ToolDefinition {
    ToolDefinition {
        name: "get_weather".into(),
        description: "Current weather of a city".into(),
        parameters: json!({"type": "object", "required": ["city"],
            "properties": {"city": {"type": "string"}}}),
    }
}

/// Sends `request` to a server that streams `events`.
async fn run(
    request: ChatRequest,
    events: &[Value],
) -> (Value, Vec<Result<ChatEvent, ProviderError>>) {
    let server = MockServer::start().await;
    let body: String = events
        .iter()
        .map(|e| format!("event: {}\ndata: {e}\n\n", e["type"].as_str().unwrap()))
        .collect();
    Mock::given(method("POST"))
        .and(path("/v1/responses"))
        .and(header("authorization", "Bearer sk-test"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "text/event-stream"))
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(format!("{}/v1", server.uri()));
    let events = p.chat(request).await.unwrap().collect().await;
    let sent = server.received_requests().await.unwrap();
    (serde_json::from_slice(&sent[0].body).unwrap(), events)
}

fn completed() -> Value {
    json!({"type": "response.completed", "response": {"status": "completed", "error": null,
        "incomplete_details": null, "usage": {
            "input_tokens": 31, "input_tokens_details": {"cached_tokens": 8, "cache_write_tokens": 0},
            "output_tokens": 10, "output_tokens_details": {"reasoning_tokens": 4},
            "total_tokens": 41}}})
}

fn finish(events: &[Result<ChatEvent, ProviderError>]) -> &str {
    match events.last() {
        Some(Ok(ChatEvent::Done {
            finish_reason: Some(reason),
            ..
        })) => reason,
        other => panic!("no end: {other:?}"),
    }
}

#[tokio::test]
async fn text_usage_and_the_request_body() {
    let mut r = request(vec![
        ChatMessage::new(Role::System, "Be brief."),
        ChatMessage::new(Role::User, "Hello"),
    ]);
    r.max_tokens = Some(100);
    let (sent, events) = run(
        r,
        &[
            json!({"type": "response.created", "response": {"status": "in_progress", "usage": null}}),
            json!({"type": "response.output_item.added", "item": {"type": "message"}}),
            json!({"type": "response.output_text.delta", "delta": "Hel"}),
            json!({"type": "response.output_text.delta", "delta": "lo"}),
            json!({"type": "response.output_text.done", "text": "Hello"}),
            json!({"type": "response.output_item.done", "item": {"type": "message",
                "content": [{"type": "output_text", "text": "Hello"}]}}),
            completed(),
        ],
    )
    .await;
    assert_eq!(
        sent,
        json!({"model": "m", "stream": true, "store": false, "max_output_tokens": 100,
            "include": ["reasoning.encrypted_content"],
            "input": [{"role": "system", "content": "Be brief."},
                {"role": "user", "content": "Hello"}]})
    );
    let events: Vec<_> = events.into_iter().map(Result::unwrap).collect();
    let delta = |content: &str| ChatEvent::Delta {
        content: content.into(),
    };
    assert_eq!(
        events,
        [
            delta("Hel"),
            delta("lo"),
            ChatEvent::Done {
                finish_reason: Some("stop".into()),
                usage: Some(Usage {
                    prompt_tokens: Some(31),
                    completion_tokens: Some(10),
                    cached_tokens: Some(8),
                    reasoning_tokens: Some(4),
                    ..Usage::default()
                }),
            }
        ]
    );
}

#[tokio::test]
async fn reasoning_travels_with_its_call_and_goes_back_before_it() {
    let mut r = request(vec![ChatMessage::new(Role::User, "Weather in Vienna?")]);
    r.tools = vec![weather()];
    r.think = Some(true);
    let (sent, events) = run(
        r.clone(),
        &[
            json!({"type": "response.reasoning_summary_part.added", "summary_index": 0}),
            json!({"type": "response.reasoning_summary_text.delta", "delta": "One."}),
            json!({"type": "response.reasoning_summary_part.added", "summary_index": 1}),
            json!({"type": "response.reasoning_summary_text.delta", "delta": "Two."}),
            json!({"type": "response.output_item.done", "item": {"type": "reasoning", "id": "rs_1",
                "summary": [{"type": "summary_text", "text": "One."}], "encrypted_content": "gAAA"}}),
            json!({"type": "response.function_call_arguments.delta", "delta": "{\"city\""}),
            json!({"type": "response.output_item.done", "item": {"type": "function_call",
                "id": "fc_1", "call_id": "call_1", "name": "get_weather",
                "arguments": "{\"city\":\"Vienna\"}", "status": "completed"}}),
            json!({"type": "response.output_item.done", "item": {"type": "function_call",
                "id": "fc_2", "call_id": "call_2", "name": "get_weather",
                "arguments": "{\"city\":\"Graz\"}", "status": "completed"}}),
            completed(),
        ],
    )
    .await;
    assert_eq!(sent["reasoning"], json!({"summary": "auto"}));
    assert_eq!(sent["tools"][0]["type"], "function");
    assert_eq!(sent["tools"][0]["name"], "get_weather");
    assert_eq!(sent["tools"][0]["strict"], false);
    assert_eq!(finish(&events), "tool_calls");
    let mut reasoning = String::new();
    let mut calls: Vec<ToolCall> = Vec::new();
    for event in events {
        match event.unwrap() {
            ChatEvent::Reasoning { content } => reasoning.push_str(&content),
            ChatEvent::ToolCall(call) => calls.push(call),
            _ => {}
        }
    }
    assert_eq!(reasoning, "One.\n\nTwo.");
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].arguments, json!({"city": "Vienna"}));
    assert_eq!(calls[1].signature, None);

    r.messages
        .push(ChatMessage::assistant_tool_calls("Let me look.", calls));
    r.messages.push(ChatMessage::tool_result("call_1", "Sunny"));
    r.messages.push(ChatMessage::tool_result("call_2", "Rain"));
    let (sent, _) = run(r, &[completed()]).await;
    let call = |id: &str, city: &str| {
        json!({"type": "function_call", "call_id": id, "name": "get_weather",
            "arguments": json!({"city": city}).to_string()})
    };
    let output = |id: &str, text: &str| json!({"type": "function_call_output", "call_id": id, "output": text});
    assert_eq!(
        sent["input"],
        json!([
            {"role": "user", "content": "Weather in Vienna?"},
            {"role": "assistant", "content": "Let me look."},
            {"type": "reasoning", "id": "rs_1", "summary": [], "encrypted_content": "gAAA"},
            call("call_1", "Vienna"), call("call_2", "Graz"),
            output("call_1", "Sunny"), output("call_2", "Rain")
        ])
    );
}

#[tokio::test]
async fn a_foreign_signature_and_unencrypted_reasoning_stay_out() {
    let mut r = request(vec![ChatMessage::new(Role::User, "hi")]);
    r.tools = vec![weather()];
    r.messages.push(ChatMessage::assistant_tool_calls(
        "",
        vec![ToolCall {
            id: "c".into(),
            name: "get_weather".into(),
            arguments: json!({}),
            signature: Some("CiQB-gemini".into()),
        }],
    ));
    r.messages.push(ChatMessage::tool_result("c", "Sunny"));
    let (sent, events) = run(
        r,
        &[
            json!({"type": "response.output_item.done",
                "item": {"type": "reasoning", "id": "rs_1", "summary": []}}),
            json!({"type": "response.output_item.done", "item": {"type": "function_call",
                "call_id": "d", "name": "get_weather", "arguments": ""}}),
            completed(),
        ],
    )
    .await;
    assert_eq!(sent["input"].as_array().unwrap().len(), 3);
    assert!(!sent.to_string().contains("gemini"));
    let Ok(ChatEvent::ToolCall(call)) = &events[0] else {
        panic!("{events:?}");
    };
    assert_eq!(call.signature, None);
    assert_eq!(call.arguments, json!({}));
}

#[tokio::test]
async fn attachments_and_structured_output() {
    let mut user = ChatMessage::new(Role::User, "Look");
    user.images = vec![ImageAttachment {
        mime_type: "image/png".into(),
        data: "iVBORw0KGgoAAAANSUhEUg==".into(),
    }];
    user.audio = vec![AudioAttachment {
        mime_type: "audio/wav".into(),
        data: "UklGRiQAAABXQVZFZm10IA==".into(),
    }];
    let mut r = request(vec![user]);
    r.response_format = Some(ResponseFormat::JsonSchema {
        name: "answer".into(),
        schema: json!({"type": "object"}),
        strict: true,
    });
    let (sent, _) = run(r, &[completed()]).await;
    assert_eq!(
        sent["input"][0]["content"],
        json!([
            {"type": "input_text", "text": "Look"},
            {"type": "input_image", "detail": "auto",
                "image_url": "data:image/png;base64,iVBORw0KGgoAAAANSUhEUg=="},
            {"type": "input_audio", "audio_url": "data:audio/wav;base64,UklGRiQAAABXQVZFZm10IA=="}
        ])
    );
    assert_eq!(
        sent["text"]["format"],
        json!({"type": "json_schema", "name": "answer", "schema": {"type": "object"}, "strict": true})
    );
}

#[tokio::test]
async fn every_way_a_reply_can_end() {
    let hi = || request(vec![ChatMessage::new(Role::User, "hi")]);
    let incomplete = |reason: &str| json!({"type": "response.incomplete", "response": {"incomplete_details": {"reason": reason}}});
    let (_, events) = run(hi(), &[incomplete("max_output_tokens")]).await;
    assert_eq!(finish(&events), "length");
    let (_, events) = run(hi(), &[incomplete("content_filter")]).await;
    assert_eq!(finish(&events), "content_filter");

    let failed = |code: &str| json!({"type": "response.failed", "response": {"error": {"code": code, "message": "no"}}});
    for (event, code) in [
        (failed("server_error"), "upstream"),
        (failed("rate_limit_exceeded"), "rateLimited"),
        (
            json!({"type": "error", "code": "context_length_exceeded", "message": "long", "param": null}),
            "contextLength",
        ),
        (
            json!({"type": "error", "error": {"code": "insufficient_quota", "message": "pay"}}),
            "rateLimited",
        ),
    ] {
        let (_, events) = run(hi(), &[event]).await;
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].as_ref().unwrap_err().code(), code);
    }

    // Cut off before its end.
    let (_, events) = run(
        hi(),
        &[json!({"type": "response.output_text.delta", "delta": "Hal"})],
    )
    .await;
    assert_eq!(events[1].as_ref().unwrap_err().code(), "invalidResponse");

    let (_, events) = run(
        hi(),
        &[
            json!({"type": "response.refusal.delta", "delta": "No."}),
            completed(),
        ],
    )
    .await;
    assert!(matches!(&events[0], Ok(ChatEvent::Delta { content }) if content == "No."));
}

#[tokio::test]
async fn live_tool_round_trip() {
    let (Ok(url), Ok(model)) = (
        std::env::var("SKY_RESPONSES_LIVE_URL"),
        std::env::var("SKY_OLLAMA_LIVE_MODEL"),
    ) else {
        eprintln!("SKY_RESPONSES_LIVE_URL or SKY_OLLAMA_LIVE_MODEL not set; skipping");
        return;
    };
    let p = provider(url);
    let mut r = request(vec![ChatMessage::new(
        Role::User,
        "What is the weather in Vienna? Use the tool.",
    )]);
    r.model = model;
    r.temperature = Some(0.0);
    r.tools = vec![weather()];
    let events: Vec<_> = p.chat(r.clone()).await.unwrap().collect().await;
    assert_eq!(finish(&events), "tool_calls");
    let call = events
        .iter()
        .find_map(|e| match e {
            Ok(ChatEvent::ToolCall(call)) => Some(call.clone()),
            _ => None,
        })
        .unwrap();
    assert_eq!(call.name, "get_weather");
    let id = call.id.clone();
    r.messages
        .push(ChatMessage::assistant_tool_calls("", vec![call]));
    r.messages
        .push(ChatMessage::tool_result(id, "Sunny, 21 degrees"));
    let events: Vec<_> = p.chat(r).await.unwrap().collect().await;
    assert_eq!(finish(&events), "stop");
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            Ok(ChatEvent::Delta { content }) => Some(content.as_str()),
            _ => None,
        })
        .collect();
    eprintln!("{text}");
    assert!(text.contains("21"), "{text}");
}

/// `max_output_tokens` includes reasoning, and models that reason unasked
/// would end a title of 24 tokens before its first word.
#[tokio::test]
async fn a_short_reply_without_reasoning_leaves_room_for_unasked_reasoning() {
    let limit = |think, max_tokens| async move {
        let mut r = request(vec![ChatMessage::new(Role::User, "Title?")]);
        r.think = think;
        r.max_tokens = max_tokens;
        run(r, &[completed()]).await.0["max_output_tokens"].clone()
    };
    assert_eq!(limit(Some(false), Some(24)).await, json!(24 + 2048));
    assert_eq!(limit(None, Some(24)).await, json!(24));
    assert_eq!(limit(Some(true), Some(24)).await, json!(24));
    assert_eq!(limit(Some(false), None).await, Value::Null);
}
