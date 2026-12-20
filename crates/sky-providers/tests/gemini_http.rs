//! HTTP-level tests for the Google Gemini provider.

use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{json, Value};
use sky_providers::gemini::GeminiProvider;
use sky_providers::{
    ChatEvent, ChatMessage, ChatRequest, ImageAttachment, Provider, ProviderError, ProviderStatus,
    RetryPolicy, Role, Usage,
};
use wiremock::matchers::{body_partial_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

const KEY: &str = "AIza-test-key-456";

fn fast_retry() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::from_millis(1),
        max_delay: Duration::from_millis(20),
    }
}

fn provider(server: &MockServer) -> GeminiProvider {
    GeminiProvider::new(&format!("{}/v1beta", server.uri()), Some(KEY.into()))
        .unwrap()
        .with_retry_policy(fast_retry())
}

fn request() -> ChatRequest {
    ChatRequest {
        model: "gemini-x".into(),
        messages: vec![
            ChatMessage::new(Role::System, "Be brief."),
            ChatMessage::new(Role::User, "Hello"),
            ChatMessage::new(Role::Assistant, "Hi!"),
            ChatMessage::new(Role::User, "How are you?"),
        ],
        temperature: Some(0.4),
        max_tokens: Some(200),
        think: None,
        ..ChatRequest::default()
    }
}

fn sse(body: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_raw(body.to_owned(), "text/event-stream")
}

const HAPPY: &str = concat!(
    "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Fi\"}],\"role\":\"model\"},\"index\":0}],\"usageMetadata\":{\"promptTokenCount\":11,\"totalTokenCount\":11},\"modelVersion\":\"gemini-x\"}\r\n\r\n",
    "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"ne.\"}],\"role\":\"model\"},\"finishReason\":\"STOP\",\"index\":0}],\"usageMetadata\":{\"promptTokenCount\":11,\"candidatesTokenCount\":3,\"totalTokenCount\":14},\"modelVersion\":\"gemini-x\"}\r\n\r\n",
);

async fn collect(p: &GeminiProvider) -> Vec<Result<ChatEvent, ProviderError>> {
    p.chat(request()).await.unwrap().collect().await
}

#[tokio::test]
async fn streams_with_the_key_in_a_header_never_in_the_url() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .and(query_param("alt", "sse"))
        .and(header("x-goog-api-key", KEY))
        .and(body_partial_json(json!({
            "systemInstruction": {"parts": [{"text": "Be brief."}]},
            "contents": [
                {"role": "user", "parts": [{"text": "Hello"}]},
                {"role": "model", "parts": [{"text": "Hi!"}]},
                {"role": "user", "parts": [{"text": "How are you?"}]}
            ],
            "generationConfig": {"temperature": 0.4, "maxOutputTokens": 200}
        })))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server);
    let events: Vec<ChatEvent> = collect(&p).await.into_iter().map(Result::unwrap).collect();
    assert_eq!(
        events,
        vec![
            ChatEvent::Delta {
                content: "Fi".into()
            },
            ChatEvent::Delta {
                content: "ne.".into()
            },
            ChatEvent::Done {
                finish_reason: Some("STOP".into()),
                usage: Some(Usage {
                    prompt_tokens: Some(11),
                    completion_tokens: Some(3),
                    ..Usage::default()
                }),
            },
        ]
    );
    for r in server.received_requests().await.unwrap() {
        let url = r.url.to_string();
        assert!(!url.contains(KEY), "key in URL: {url}");
        assert!(!url.contains("key="), "{url}");
    }
    let body: Value =
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
    assert!(!body.to_string().contains(KEY));
}

#[tokio::test]
async fn lists_only_generate_content_models_with_limits() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1beta/models"))
        .and(header("x-goog-api-key", KEY))
        .and(query_param("pageToken", "page2"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": [
            {"name": "models/gemini-a", "displayName": "Gemini A", "inputTokenLimit": 1048576,
             "outputTokenLimit": 65536, "supportedGenerationMethods": ["generateContent", "countTokens"],
             "thinking": true}
        ]})))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/v1beta/models"))
        .and(query_param("pageSize", "1000"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": [
            {"name": "models/embedding-x", "displayName": "Embedding", "inputTokenLimit": 2048,
             "outputTokenLimit": 1, "supportedGenerationMethods": ["embedContent"]},
            {"name": "models/gemini-b", "displayName": "Gemini B", "inputTokenLimit": 32000,
             "outputTokenLimit": 8192, "supportedGenerationMethods": ["generateContent"]}
        ], "nextPageToken": "page2"})))
        .mount(&server)
        .await;
    let models = provider(&server).list_models().await.unwrap();
    let ids: Vec<_> = models.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, ["gemini-a", "gemini-b"]);
    let a = &models[0];
    assert_eq!(a.display_name, "Gemini A");
    assert_eq!(a.capabilities.context_window, Some(1_048_576));
    assert_eq!(a.capabilities.max_output_tokens, Some(65_536));
    assert_eq!(a.capabilities.reasoning, Some(true));
    assert_eq!(a.capabilities.vision, None);
    let b = &models[1].capabilities;
    assert_eq!(b.context_window, Some(32_000));
    assert_eq!(b.reasoning, None);
    for r in server.received_requests().await.unwrap() {
        assert!(!r.url.to_string().contains(KEY));
    }
}

#[tokio::test]
async fn invalid_key_reported_as_400_is_an_auth_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": {
            "code": 400, "message": "API key not valid. Please pass a valid API key.",
            "status": "INVALID_ARGUMENT"}})))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert_eq!(err.code(), "auth");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn forbidden_is_an_auth_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(ResponseTemplate::new(403).set_body_json(json!({"error": {
            "code": 403, "message": "Permission denied", "status": "PERMISSION_DENIED"}})))
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server)
            .chat(request())
            .await
            .err()
            .unwrap()
            .code(),
        "auth"
    );
}

#[tokio::test]
async fn rate_limit_is_retried_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(
            ResponseTemplate::new(429)
                .insert_header("retry-after", "0")
                .set_body_json(json!({"error": {"code": 429, "message": "quota", "status": "RESOURCE_EXHAUSTED"}})),
        )
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(sse(HAPPY))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 3);
    assert!(events.iter().all(Result::is_ok));
    assert_eq!(server.received_requests().await.unwrap().len(), 2);
}

#[tokio::test]
async fn token_limit_errors_are_context_length() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(ResponseTemplate::new(400).set_body_json(json!({"error": {
            "code": 400,
            "message": "The input token count (1100000) exceeds the maximum number of tokens allowed (1048576).",
            "status": "INVALID_ARGUMENT"}})))
        .mount(&server)
        .await;
    let err = provider(&server).chat(request()).await.err().unwrap();
    assert_eq!(err.code(), "contextLength");
}

#[tokio::test]
async fn unknown_model_is_model_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({"error": {
            "code": 404, "message": "models/gemini-x is not found for API version v1beta", "status": "NOT_FOUND"}})))
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server)
            .chat(request())
            .await
            .err()
            .unwrap()
            .code(),
        "modelNotFound"
    );
}

#[tokio::test]
async fn mid_stream_error_chunk_is_not_retried() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Hi\"}]}}]}\n\n",
        "data: {\"error\":{\"code\":503,\"message\":\"model overloaded\",\"status\":\"UNAVAILABLE\"}}\n\n",
    );
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(sse(body))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(matches!(events[0], Ok(ChatEvent::Delta { .. })));
    assert_eq!(events[1].as_ref().unwrap_err().code(), "upstream");
    assert_eq!(server.received_requests().await.unwrap().len(), 1);
}

#[tokio::test]
async fn blocked_prompt_is_reported() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(sse(
            "data: {\"promptFeedback\":{\"blockReason\":\"SAFETY\"}}\n\n",
        ))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 1);
    assert!(events[0]
        .as_ref()
        .unwrap_err()
        .to_string()
        .contains("SAFETY"));
}

#[tokio::test]
async fn stream_without_finish_reason_is_truncated() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(sse(
            "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Hi\"}]}}]}\n\n",
        ))
        .mount(&server)
        .await;
    let events = collect(&provider(&server)).await;
    assert_eq!(events.len(), 2);
    assert_eq!(events[1].as_ref().unwrap_err().code(), "invalidResponse");
}

#[tokio::test]
async fn missing_key_fails_locally() {
    let server = MockServer::start().await;
    let p = GeminiProvider::new(&format!("{}/v1beta", server.uri()), None).unwrap();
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
async fn model_ids_are_encoded_as_one_path_segment() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(404).set_body_string("nope"))
        .mount(&server)
        .await;
    let mut r = request();
    r.model = "../v1/admin?x=1".into();
    let p = provider(&server).with_retry_policy(RetryPolicy::no_retry());
    let _ = p.chat(r).await;
    let seen = &server.received_requests().await.unwrap()[0];
    assert!(
        seen.url.path().starts_with("/v1beta/models/"),
        "{}",
        seen.url
    );
    assert_eq!(seen.url.query(), Some("alt=sse"));
}

#[tokio::test]
async fn status_uses_the_header_key() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/v1beta/models"))
        .and(header("x-goog-api-key", KEY))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"models": []})))
        .mount(&server)
        .await;
    assert_eq!(
        provider(&server).status().await,
        ProviderStatus::Available { version: None }
    );
}

#[tokio::test]
async fn thought_parts_become_reasoning_events() {
    let server = MockServer::start().await;
    let body = concat!(
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"Considering.\",\"thought\":true}],\"role\":\"model\"}}]}\r\n\r\n",
        "data: {\"candidates\":[{\"content\":{\"parts\":[{\"text\":\"More.\",\"thought\":true},{\"text\":\"Fine.\"}],\"role\":\"model\"},\"finishReason\":\"STOP\"}],\"usageMetadata\":{\"promptTokenCount\":4,\"candidatesTokenCount\":2,\"thoughtsTokenCount\":6}}\r\n\r\n",
    );
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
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
                content: "Considering.".into()
            },
            ChatEvent::Reasoning {
                content: "More.".into()
            },
            ChatEvent::Delta {
                content: "Fine.".into()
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
async fn images_become_inline_data_parts_before_the_text() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let p = provider(&server);
    let _: Vec<_> = p
        .chat(image_request("gemini-x"))
        .await
        .unwrap()
        .collect()
        .await;
    let body: Value =
        serde_json::from_slice(&server.received_requests().await.unwrap()[0].body).unwrap();
    let contents = body["contents"].as_array().unwrap();
    assert_eq!(
        contents[0],
        json!({"role": "user", "parts": [{"text": "Earlier text only"}]})
    );
    assert_eq!(
        contents[2],
        json!({
            "role": "user",
            "parts": [
                {"inlineData": {"mimeType": "image/png", "data": PNG_B64}},
                {"text": "What is this?"}
            ]
        })
    );
}

#[tokio::test]
async fn adjacent_system_messages_become_one_instruction() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1beta/models/gemini-x:streamGenerateContent"))
        .respond_with(sse(HAPPY))
        .expect(1)
        .mount(&server)
        .await;
    let mut r = request();
    r.messages
        .insert(1, ChatMessage::new(Role::System, "Answer in English."));
    let _: Vec<_> = provider(&server).chat(r).await.unwrap().collect().await;
    let req = &server.received_requests().await.unwrap()[0];
    assert_eq!(req.headers["content-type"], "application/json");
    let body: Value = serde_json::from_slice(&req.body).unwrap();
    assert_eq!(
        body["systemInstruction"],
        json!({"parts": [{"text": "Be brief.\n\nAnswer in English."}]})
    );
    assert_eq!(body["contents"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn gif_images_are_refused_before_any_request() {
    let server = MockServer::start().await;
    let mut r = image_request("gemini-x");
    r.messages[2].images[0] = ImageAttachment {
        mime_type: "image/gif".into(),
        // "GIF89a" plus padding bytes, base64.
        data: "R0lGODlhAAAA".into(),
    };
    let err = provider(&server).chat(r).await.err().unwrap();
    assert_eq!(err.code(), "invalidRequest");
    assert!(err.to_string().contains("GIF"), "{err}");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn requests_over_the_inline_limit_are_refused_before_any_request() {
    let server = MockServer::start().await;
    let mut r = image_request("gemini-x");
    // Two images of about 8 MB each: within Sky's own limits, but together
    // over Gemini's 20 MB request limit once base64-encoded.
    let big = ImageAttachment {
        mime_type: "image/png".into(),
        data: "A".repeat(11_000_000),
    };
    r.messages[2].images = vec![big.clone(), big];
    let err = provider(&server).chat(r).await.err().unwrap();
    assert_eq!(err.code(), "invalidRequest");
    assert!(err.to_string().contains("20 MB"), "{err}");
    assert!(server.received_requests().await.unwrap().is_empty());
}
