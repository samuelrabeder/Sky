//! HTTP-level tests for the OpenAI-compatible provider.

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use sky_providers::openai_compat::{OpenAiCompatConfig, OpenAiCompatProvider};
use sky_providers::{
    ChatEvent, ChatMessage, ChatRequest, ImageAttachment, Provider, ProviderError, ProviderKind,
    ProviderStatus, RetryPolicy, Role, Usage,
};
use wiremock::matchers::{body_partial_json, header, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "sk-test-key-123";

fn fast_retry() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::from_millis(1),
        max_delay: Duration::from_millis(20),
    }
}

fn config(server: &MockServer, key: Option<&str>, requires_key: bool) -> OpenAiCompatConfig {
    OpenAiCompatConfig {
        id: "test".into(),
        name: "Test AI".into(),
        kind: ProviderKind::Remote,
        base_url: format!("{}/v1", server.uri()),
        api_key: key.map(Into::into),
        requires_api_key: requires_key,
        https_unless_loopback: true,
        dialect: sky_providers::Dialect::Generic,
    }
}

fn provider(server: &MockServer) -> OpenAiCompatProvider {
    OpenAiCompatProvider::new(config(server, Some(KEY), true))
        .unwrap()
        .with_retry_policy(fast_retry())
}

fn request() -> ChatRequest {
    ChatRequest {
        model: "gpt-x".into(),
        messages: vec![
            ChatMessage::new(Role::System, "Be brief."),
            ChatMessage::new(Role::User, "Hello"),
        ],
        temperature: Some(0.2),
        max_tokens: None,
        think: None,
        ..ChatRequest::default()
    }
}

fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "text/event-stream")
}

const HAPPY: &str = concat!(
    "data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"Hel\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"},\"finish_reason\":null}]}\n\n",
    "data: {\"id\":\"1\",\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
    "data: {\"id\":\"1\",\"choices\":[],\"usage\":{\"prompt_tokens\":9,\"completion_tokens\":2,\"total_tokens\":11}}\n\n",
    "data: [DONE]\n\n",
);

async fn collect(p: &OpenAiCompatProvider) -> Vec<Result<ChatEvent, ProviderError>> {
    p.chat(request()).await.unwrap().collect().await
}

#[tokio::test]
async fn lists_plain_models_with_unknown_capabilities() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "object": "list",
            "data": [{"id": "b-model", "object": "model"}, {"id": "a-model", "object": "model"},
                     {"id": "a-model", "object": "model"}, {"object": "model"}]
        })))
        .mount(&server)
        .await;
    let models = provider(&server).list_models().await.unwrap();
    let ids: Vec<_> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["a-model", "b-model"]);
    assert_eq!(models[0].display_name, "a-model");
    assert_eq!(models[0].capabilities, Default::default());
    assert!(models[0].capabilities.streaming);
    assert_eq!(models[0].capabilities.vision, None);
}

#[tokio::test]
async fn lists_openrouter_style_capabilities() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [
            {"id": "vendor/vision", "name": "Vendor: Vision", "context_length": 200000,
             "architecture": {"input_modalities": ["text", "image"], "output_modalities": ["text"]},
             "supported_parameters": ["tools", "structured_outputs", "reasoning", "temperature"],
             "top_provider": {"max_completion_tokens": 8192}},
            {"id": "vendor/text", "name": "Vendor: Text", "context_length": 8000,
             "architecture": {"input_modalities": ["text"], "output_modalities": ["text"]},
             "supported_parameters": ["temperature"], "top_provider": {"max_completion_tokens": null}},
            {"id": "vendor/painter", "name": "Painter",
             "architecture": {"input_modalities": ["text"], "output_modalities": ["image"]}}
        ]})))
        .mount(&server)
        .await;
    let models = provider(&server).list_models().await.unwrap();
    assert_eq!(models.len(), 2, "image generators are not chat models");
    let text = &models[0];
    assert_eq!(text.id, "vendor/text");
    assert_eq!(text.display_name, "Vendor: Text");
    assert_eq!(text.capabilities.vision, Some(false));
    assert_eq!(text.capabilities.tool_calling, Some(false));
    assert_eq!(text.capabilities.context_window, Some(8000));
    assert_eq!(text.capabilities.max_output_tokens, None);
    let vision = &models[1].capabilities;
    assert_eq!(vision.vision, Some(true));
    assert_eq!(vision.tool_calling, Some(true));
    assert_eq!(vision.structured_output, Some(true));
    assert_eq!(vision.reasoning, Some(true));
    assert_eq!(vision.audio_input, Some(false));
    assert_eq!(vision.context_window, Some(200_000));
    assert_eq!(vision.max_output_tokens, Some(8192));
}

#[tokio::test]
async fn streams_deltas_usage_and_done() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("authorization", format!("Bearer {KEY}").as_str()))
        .and(body_partial_json(json!({
            "model": "gpt-x",
            "stream": true,
            "stream_options": {"include_usage": true},
            "temperature": 0.2,
            "messages": [{"role": "system", "content": "Be brief."}, {"role": "user", "content": "Hello"}]
        })))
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
                content: "Hel".into()
            },
            ChatEvent::Delta {
                content: "lo".into()
            },
            ChatEvent::Done {
                finish_reason: Some("stop".into()),
                usage: Some(Usage {
                    prompt_tokens: Some(9),
                    completion_tokens: Some(2),
                    ..Usage::default()
                }),
            },
        ]
    );
}

#[tokio::test]
async fn crlf_framing_and_missing_done_sentinel_are_accepted() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hi\"}}]}\r\n\r\n",
        ": keep-alive\r\n\r\n",
        "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"length\"}]}\r\n\r\n",
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(body))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(
        matches!(&events[1], Ok(ChatEvent::Done { finish_reason: Some(r), usage: None }) if r == "length")
    );
}

#[tokio::test]
async fn reasoning_fields_become_reasoning_events_never_deltas() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"thinking\",\"content\":null}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning\":\"more\"}}]}\n\n",
        "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"\",\"content\":\"answer\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\n\n",
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(body))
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
            ChatEvent::Reasoning {
                content: "thinking".into()
            },
            ChatEvent::Reasoning {
                content: "more".into()
            },
            ChatEvent::Delta {
                content: "answer".into()
            },
            ChatEvent::Done {
                finish_reason: Some("stop".into()),
                usage: None
            },
        ]
    );
}

#[tokio::test]
async fn truncated_stream_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(
            "data: {\"choices\":[{\"delta\":{\"content\":\"part\"}}]}\n\n",
        ))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 2);
    assert!(events[0].is_ok());
    assert_eq!(events[1].as_ref().unwrap_err().code(), "invalidResponse");
}

#[tokio::test]
async fn unauthorized_is_an_auth_error_without_retry() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(401).set_body_json(
            json!({"error": {"message": format!("Incorrect API key provided: {KEY}"), "type": "invalid_request_error"}}),
        ))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert_eq!(err.code(), "auth");
    assert!(!err.to_string().contains(KEY), "key leaked into: {err}");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn rate_limit_is_retried_honouring_retry_after_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "0")
                .set_body_json(json!({"error": {"message": "slow down"}})),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(HAPPY))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 3);
    assert!(events.iter().all(Result::is_ok));
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn persistent_rate_limit_reports_retry_after() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert_eq!(err.code(), "rateLimited");
    assert_eq!(err.retry_after(), Some(Duration::ZERO));
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
    let json = serde_json::to_value(&err).unwrap();
    assert_eq!(json["retryAfterMs"], 0);
}

#[tokio::test]
async fn long_retry_after_is_reported_not_waited_for() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "120"))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert_eq!(err.retry_after(), Some(Duration::from_secs(120)));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn server_errors_are_retried_up_to_three_attempts() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503).set_body_string("unavailable"))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert!(matches!(err, ProviderError::Http { status: 503, .. }));
    assert_eq!(server.received_requests().await.unwrap().len(), 3);
}

#[tokio::test]
async fn no_retry_after_the_stream_started() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\n",
        "data: {\"error\":{\"message\":\"upstream exploded\",\"code\":500}}\n\n",
    );
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(body))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(matches!(events[0], Ok(ChatEvent::Delta { .. })));
    let err = events[1].as_ref().unwrap_err();
    assert_eq!(err.code(), "upstream");
    assert!(err.to_string().contains("upstream exploded"));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn context_length_errors_are_classified() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": {
            "message": "This model's maximum context length is 8192 tokens. However, your messages resulted in 9000 tokens.",
            "type": "invalid_request_error", "code": "context_length_exceeded"}})))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert_eq!(err.code(), "contextLength");
    assert!(err.to_string().contains("8192"));
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn unknown_model_maps_to_model_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(404).set_body_json(
            json!({"error": {"message": "The model `gpt-x` does not exist", "code": "model_not_found"}}),
        ))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert_eq!(err.code(), "modelNotFound");
}

#[tokio::test]
async fn stream_options_rejection_falls_back_once_without_them() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(
            json!({"stream_options": {"include_usage": true}}),
        ))
        .respond_with(ResponseTemplate::new(400).set_body_json(
            json!({"error": {"message": "Unrecognized request argument supplied: stream_options"}}),
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(HAPPY))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert!(events.iter().all(Result::is_ok), "{events:?}");
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2, "exactly one fallback request");
    let first: Value = serde_json::from_slice(&requests[0].body).unwrap();
    let second: Value = serde_json::from_slice(&requests[1].body).unwrap();
    assert!(first.get("stream_options").is_some());
    assert!(second.get("stream_options").is_none());
    assert_eq!(second["stream"], true);
}

#[tokio::test]
async fn other_bad_requests_do_not_trigger_the_fallback() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(
            ResponseTemplate::new(400)
                .set_body_json(json!({"error": {"message": "bad temperature"}})),
        )
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert_eq!(err.code(), "http");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn max_tokens_is_forwarded_when_set() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({"max_tokens": 64})))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let mut r = request();
    r.max_tokens = Some(64);
    let events: Vec<_> = provider(&server).chat(r).await.unwrap().collect().await;
    assert!(events.iter().all(Result::is_ok));
}

#[tokio::test]
async fn missing_key_fails_before_any_request() {
    let server = MockServer::start().await;
    let p = OpenAiCompatProvider::new(config(&server, None, true)).unwrap();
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
async fn keyless_local_server_works_without_authorization_header() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"data": [{"id": "local"}]})))
        .mount(&server)
        .await;
    let mut cfg = config(&server, None, false);
    cfg.kind = ProviderKind::Local;
    let p = OpenAiCompatProvider::new(cfg).unwrap();
    assert_eq!(
        p.status().await,
        ProviderStatus::Available { version: None }
    );
    assert_eq!(p.list_models().await.unwrap().len(), 1);
    let requests = server.received_requests().await.unwrap();
    assert!(requests
        .iter()
        .all(|r| !r.headers.contains_key("authorization")));
    assert_eq!(p.info().kind, ProviderKind::Local);
}

#[tokio::test]
async fn status_reflects_the_http_outcome() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(401))
        .mount(&server)
        .await;
    match provider(&server).status().await {
        ProviderStatus::Unavailable { reason } => {
            assert!(reason.contains("401"), "{reason}");
            assert!(!reason.contains(KEY));
        }
        other => panic!("{other:?}"),
    }
    let dead = OpenAiCompatProvider::new(OpenAiCompatConfig {
        base_url: "http://127.0.0.1:9/v1".into(),
        ..config(&server, None, false)
    })
    .unwrap();
    assert!(matches!(
        dead.status().await,
        ProviderStatus::Unavailable { .. }
    ));
}

#[tokio::test]
async fn invalid_requests_never_reach_the_network() {
    let server = MockServer::start().await;
    let mut r = request();
    r.model = " ".into();
    assert_eq!(
        provider(&server).chat(r).await.err().unwrap().code(),
        "invalidRequest"
    );
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn plain_http_to_a_remote_host_is_rejected_when_https_is_required() {
    let cfg = OpenAiCompatConfig {
        id: "x".into(),
        name: "X".into(),
        kind: ProviderKind::Remote,
        base_url: "http://api.example.com/v1".into(),
        api_key: Some(KEY.into()),
        requires_api_key: true,
        https_unless_loopback: true,
        dialect: sky_providers::Dialect::Generic,
    };
    let err = OpenAiCompatProvider::new(cfg.clone()).err().unwrap();
    assert_eq!(err.code(), "config");
    assert!(!err.to_string().contains(KEY));
    assert!(!format!("{cfg:?}").contains(KEY));
}

#[tokio::test]
async fn redirects_are_not_followed_and_never_receive_the_key() {
    let target = MockServer::start().await;
    Mock::given(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&target)
        .await;
    let origin = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(
            ResponseTemplate::new(307)
                .insert_header("location", format!("{}/v1/models", target.uri()).as_str()),
        )
        .mount(&origin)
        .await;
    let err = provider(&origin).list_models().await.err().unwrap();
    assert!(
        matches!(err, ProviderError::Http { status: 307, .. }),
        "{err:?}"
    );
    assert!(target.received_requests().await.unwrap().is_empty());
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
async fn images_become_content_parts_with_data_urls_only_when_present() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server);
    let _: Vec<_> = p
        .chat(image_request("gpt-x"))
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
    assert_eq!(messages[1], json!({"role": "assistant", "content": "Ok"}));
    assert_eq!(
        messages[2],
        json!({
            "role": "user",
            "content": [
                {"type": "text", "text": "What is this?"},
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{PNG_B64}")}}
            ]
        })
    );
}

async fn sent_bodies(server: &MockServer) -> Vec<Value> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| serde_json::from_slice(&r.body).unwrap())
        .collect()
}

#[tokio::test]
async fn image_only_messages_have_no_empty_text_part() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(header("content-type", "application/json"))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let mut request = image_request("gpt-x");
    request.messages[2].content.clear();
    let _: Vec<_> = provider(&server)
        .chat(request)
        .await
        .unwrap()
        .collect()
        .await;
    let body = &sent_bodies(&server).await[0];
    assert_eq!(
        body["messages"][2],
        json!({
            "role": "user",
            "content": [
                {"type": "image_url", "image_url": {"url": format!("data:image/png;base64,{PNG_B64}")}}
            ]
        })
    );
}

#[tokio::test]
async fn adjacent_system_messages_are_sent_as_one() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let mut request = request();
    request
        .messages
        .insert(1, ChatMessage::new(Role::System, "Answer in English."));
    let _: Vec<_> = provider(&server)
        .chat(request)
        .await
        .unwrap()
        .collect()
        .await;
    let body = &sent_bodies(&server).await[0];
    assert_eq!(
        body["messages"],
        json!([
            {"role": "system", "content": "Be brief.\n\nAnswer in English."},
            {"role": "user", "content": "Hello"}
        ])
    );
}

#[tokio::test]
async fn retries_send_the_same_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(503))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(sse(HAPPY))
        .mount(&server)
        .await;
    let _: Vec<_> = provider(&server)
        .chat(image_request("gpt-x"))
        .await
        .unwrap()
        .collect()
        .await;
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].body, requests[1].body);
    for r in &requests {
        assert_eq!(r.headers["content-type"], "application/json");
    }
}

#[tokio::test]
async fn a_local_provider_hides_and_refuses_ollama_cloud_models() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1/models"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "data": [{"id": "llama3.2"}, {"id": "gpt-oss:cloud"}, {"id": "gpt-oss:120b-cloud"}]
        })))
        .mount(&server)
        .await;
    let mut cfg = config(&server, None, false);
    cfg.kind = ProviderKind::Local;
    let p = OpenAiCompatProvider::new(cfg).unwrap();
    let models = p.list_models().await.unwrap();
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].id, "llama3.2");
    let mut r = request();
    r.model = "gpt-oss:120b-cloud".into();
    let err = p.chat(r).await.err().unwrap();
    assert!(matches!(err, ProviderError::InvalidRequest(_)), "{err:?}");
    let sent = server.received_requests().await.unwrap();
    assert!(sent.iter().all(|r| r.url.path() == "/v1/models"));
}
