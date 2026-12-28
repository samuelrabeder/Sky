//! HTTP-level tests for the Anthropic Messages API provider.

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use sky_providers::anthropic::AnthropicProvider;
use sky_providers::{
    ChatEvent, ChatMessage, ChatRequest, ImageAttachment, Provider, ProviderError, ProviderKind,
    ProviderStatus, RetryPolicy, Role, Usage,
};
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = concat!("sk", "-ant-test-key");

fn fast_retry() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::from_millis(1),
        max_delay: Duration::from_millis(20),
    }
}

fn provider(server: &MockServer) -> AnthropicProvider {
    AnthropicProvider::new(&format!("{}/v1", server.uri()), Some(KEY.into()))
        .unwrap()
        .with_retry_policy(fast_retry())
}

fn request() -> ChatRequest {
    ChatRequest {
        model: "claude-x".into(),
        messages: vec![
            ChatMessage::new(Role::System, "Answer in French."),
            ChatMessage::new(Role::User, "Hello"),
        ],
        temperature: None,
        max_tokens: None,
        think: None,
        ..ChatRequest::default()
    }
}

fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "text/event-stream")
}

const HAPPY: &str = concat!(
    "event: message_start\n",
    "data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_1\",\"type\":\"message\",\"role\":\"assistant\",\"content\":[],\"model\":\"claude-x\",\"stop_reason\":null,\"usage\":{\"input_tokens\":25,\"output_tokens\":1}}}\n\n",
    "event: content_block_start\n",
    "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n",
    "event: ping\n",
    "data: {\"type\": \"ping\"}\n\n",
    "event: content_block_delta\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Bon\"}}\n\n",
    "event: content_block_delta\n",
    "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"jour\"}}\n\n",
    "event: content_block_stop\n",
    "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
    "event: message_delta\n",
    "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\",\"stop_sequence\":null},\"usage\":{\"output_tokens\":15}}\n\n",
    "event: message_stop\n",
    "data: {\"type\":\"message_stop\"}\n\n",
);

async fn collect(p: &AnthropicProvider) -> Vec<Result<ChatEvent, ProviderError>> {
    p.chat(request()).await.unwrap().collect().await
}

#[tokio::test]
async fn streams_text_usage_and_stop_reason() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(header("x-api-key", KEY))
        .and(header("anthropic-version", "2023-06-01"))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let events: Vec<ChatEvent> = collect(&provider(&server))
        .await
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        events,
        vec![
            ChatEvent::Delta {
                content: "Bon".into()
            },
            ChatEvent::Delta {
                content: "jour".into()
            },
            ChatEvent::Done {
                finish_reason: Some("end_turn".into()),
                usage: Some(Usage {
                    prompt_tokens: Some(25),
                    completion_tokens: Some(15),
                    ..Usage::default()
                }),
            },
        ]
    );
}

#[tokio::test]
async fn system_messages_go_to_the_system_field_and_max_tokens_defaults() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(body_partial_json(json!({
            "model": "claude-x",
            "stream": true,
            "max_tokens": 4096,
            "system": "Answer in French.",
            "messages": [{"role": "user", "content": "Hello"}]
        })))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    collect(&provider(&server)).await;
    let body: Value =
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
    // The system text must not also appear as a message.
    assert_eq!(body["messages"].as_array().unwrap().len(), 1);
    assert!(body.get("temperature").is_none());
}

#[tokio::test]
async fn explicit_max_tokens_is_used() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .and(body_partial_json(json!({"max_tokens": 321})))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let mut r = request();
    r.max_tokens = Some(321);
    let events: Vec<_> = provider(&server).chat(r).await.unwrap().collect().await;
    assert!(events.iter().all(Result::is_ok));
}

#[tokio::test]
async fn lists_paginated_models_with_capabilities() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("x-api-key", KEY))
        .and(header("anthropic-version", "2023-06-01"))
        .and(query_param("after_id", "claude-b"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{"type": "model", "id": "claude-a", "display_name": "Claude A",
                      "max_input_tokens": null, "max_tokens": null, "capabilities": null}],
            "first_id": "claude-a", "last_id": "claude-a", "has_more": false
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{"type": "model", "id": "claude-b", "display_name": "Claude B",
                      "created_at": "2026-01-01T00:00:00Z", "max_input_tokens": 200000, "max_tokens": 64000,
                      "capabilities": {"image_input": {"supported": true},
                                       "structured_outputs": {"supported": false},
                                       "thinking": {"supported": true, "types": {"adaptive": {"supported": true}}}}}],
            "first_id": "claude-b", "last_id": "claude-b", "has_more": true
        })))
        .mount(&server)
        .await;
    let models = provider(&server).list_models().await.unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].id, "claude-a");
    assert_eq!(models[0].capabilities, Default::default());
    assert_eq!(models[1].display_name, "Claude B");
    let c = &models[1].capabilities;
    assert_eq!(c.vision, Some(true));
    assert_eq!(c.structured_output, Some(false));
    assert_eq!(c.reasoning, Some(true));
    assert_eq!(c.tool_calling, None);
    assert_eq!(c.context_window, Some(200_000));
    assert_eq!(c.max_output_tokens, Some(64_000));
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn invalid_key_is_an_auth_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(401).set_body_json(json!({
            "type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}})))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert_eq!(err.code(), "auth");
    assert!(err.to_string().contains("invalid x-api-key"));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn rate_limit_retry_after_then_success() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "0")
                .set_body_json(json!({"type": "error", "error": {"type": "rate_limit_error", "message": "slow"}})),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(sse(HAPPY))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 3);
    assert!(events.iter().all(Result::is_ok));
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn overloaded_529_is_retried() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(529).set_body_json(json!({
            "type": "error", "error": {"type": "overloaded_error", "message": "Overloaded"}})))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert!(
        matches!(err, ProviderError::Http { status: 529, .. }),
        "{err:?}"
    );
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn mid_stream_error_event_is_not_retried() {
    let server = MockServer::start().await;
    let body = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":3,\"output_tokens\":1}}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n\n",
        "event: error\n",
        "data: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n",
    );
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(sse(body))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(matches!(events[0], Ok(ChatEvent::Delta { .. })));
    let err = events[1].as_ref().unwrap_err();
    assert_eq!(err.code(), "upstream");
    assert!(err.to_string().contains("Overloaded"));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn stream_without_message_stop_is_truncated() {
    let server = MockServer::start().await;
    let body = concat!(
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"Hi\"}}\n\n",
    );
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(sse(body))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].as_ref().unwrap_err().code(), "invalidResponse");
}

#[tokio::test]
async fn prompt_too_long_is_a_context_length_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({
            "type": "error",
            "error": {"type": "invalid_request_error", "message": "prompt is too long: 250000 tokens > 200000 maximum"}})))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert_eq!(err.code(), "contextLength");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn missing_key_fails_locally() {
    let server = MockServer::start().await;
    let p = AnthropicProvider::new(&format!("{}/v1", server.uri()), None).unwrap();
    assert_eq!(p.chat(request()).await.err().unwrap().code(), "auth");
    assert_eq!(p.list_models().await.err().unwrap().code(), "auth");
    assert_eq!(
        p.status().await,
        ProviderStatus::Unavailable {
            reason: "API key missing".into()
        }
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn info_is_remote_and_hides_the_key() {
    let server = MockServer::start().await;
    let p = provider(&server).with_identity("claude-work", "Claude (work)");
    let info = p.info();
    assert_eq!(info.id, "claude-work");
    assert_eq!(info.kind, ProviderKind::Remote);
    assert!(!format!("{p:?} {info:?}").contains(KEY));
}

#[tokio::test]
async fn status_checks_the_models_endpoint() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(query_param("limit", "1"))
        .and(header("x-api-key", KEY))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"data": [], "has_more": false})),
        )
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server).status().await,
        ProviderStatus::Available { version: None }
    );
}

#[tokio::test]
async fn thinking_deltas_become_reasoning_events() {
    let server = MockServer::start().await;
    let body = concat!(
        "event: message_start\n",
        "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":5,\"output_tokens\":1}}}\n\n",
        "event: content_block_start\n",
        "data: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"Let me \"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"think.\"}}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"signature_delta\",\"signature\":\"EqQB\"}}\n\n",
        "event: content_block_stop\n",
        "data: {\"type\":\"content_block_stop\",\"index\":0}\n\n",
        "event: content_block_delta\n",
        "data: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Done.\"}}\n\n",
        "event: message_delta\n",
        "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":9}}\n\n",
        "event: message_stop\n",
        "data: {\"type\":\"message_stop\"}\n\n",
    );
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(sse(body))
        .mount(&server)
        .await;
    let events: Vec<ChatEvent> = collect(&provider(&server))
        .await
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(
        events[..3],
        [
            ChatEvent::Reasoning {
                content: "Let me ".into()
            },
            ChatEvent::Reasoning {
                content: "think.".into()
            },
            ChatEvent::Delta {
                content: "Done.".into()
            },
        ]
    );
    assert!(matches!(events[3], ChatEvent::Done { .. }));
    assert_eq!(events.len(), 4);
}

const PNG_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGP4z8AAAAMBAQDJ/pLvAAAAAElFTkSuQmCC";

fn image_request(model: &str) -> ChatRequest {
    let mut user = ChatMessage::new(Role::User, "What is this?");
    user.images = vec![ImageAttachment {
        mime_type: "image/png".into(),
        data: PNG_B64.into(),
    }];
    ChatRequest {
        model: model.into(),
        messages: vec![
            ChatMessage::new(Role::User, "Earlier text only"),
            ChatMessage::new(Role::Assistant, "Ok"),
            user,
        ],
        temperature: None,
        max_tokens: None,
        think: None,
        ..ChatRequest::default()
    }
}

#[tokio::test]
async fn images_become_base64_image_blocks_before_the_text() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server);
    let _: Vec<_> = p
        .chat(image_request("claude-x"))
        .await
        .unwrap()
        .collect()
        .await;
    let body: Value =
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        messages[0],
        json!({"role": "user", "content": "Earlier text only"})
    );
    assert_eq!(
        messages[2],
        json!({
            "role": "user",
            "content": [
                {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": PNG_B64}},
                {"type": "text", "text": "What is this?"}
            ]
        })
    );
}

#[tokio::test]
async fn an_image_only_message_has_no_empty_text_block() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(sse(HAPPY))
        .mount(&server)
        .await;
    let mut req = image_request("claude-x");
    req.messages[2].content.clear();
    let _: Vec<_> = provider(&server).chat(req).await.unwrap().collect().await;
    let body: Value =
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
    let content = body["messages"][2]["content"].as_array().unwrap();
    assert_eq!(content.len(), 1);
    assert_eq!(content[0]["type"], "image");
}

#[tokio::test]
async fn images_over_five_mib_are_refused_before_any_request() {
    let server = MockServer::start().await;
    let mut r = image_request("claude-x");
    r.messages[2].images[0].data = "A".repeat(5 * 1024 * 1024 + 4);
    let err = provider(&server).chat(r).await.err().unwrap();
    assert_eq!(err.code(), "invalidRequest");
    assert!(err.to_string().contains("5 MiB"), "{err}");
    assert!(server.received_requests().await.unwrap().is_empty());
    // Exactly at the limit is sent.
    Mock::given(method("POST"))
        .and(path("/v1/messages"))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let mut r = image_request("claude-x");
    r.messages[2].images[0].data = "A".repeat(5 * 1024 * 1024);
    let _: Vec<_> = provider(&server).chat(r).await.unwrap().collect().await;
}
