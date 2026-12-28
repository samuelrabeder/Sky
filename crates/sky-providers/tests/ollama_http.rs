//! HTTP-level tests for the Ollama provider against a mock server that
//! replays response shapes documented in Ollama's REST API reference.

use std::future::Future;
use std::time::Duration;

use futures_util::StreamExt;
use sky_providers::ollama::OllamaProvider;
use sky_providers::{
    ChatEvent, ChatMessage, ChatRequest, ImageAttachment, KeepAlive, ModelCapabilities, Provider,
    ProviderError, ProviderStatus, RetryPolicy, Role, RuntimeOptions,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// Hard ceiling so a regression in a timeout test fails instead of hanging.
const TEST_DEADLINE: Duration = Duration::from_secs(20);

/// Serves one connection with a hand-written HTTP response, for behaviour
/// wiremock cannot express (stalling or dying halfway through a body).
async fn raw_server<F, Fut>(script: F) -> String
where
    F: FnOnce(TcpStream) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let head = read_request(&mut socket).await;
            if head.starts_with("post /api/show ") {
                // The check before every chat; this server has no such API.
                let reply =
                    "HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
                socket.write_all(reply.as_bytes()).await.unwrap();
                continue;
            }
            script(socket).await;
            break;
        }
    });
    url
}

/// Consumes one HTTP request (head and body) so closing the socket later
/// does not reset the connection under the client.
async fn read_request(socket: &mut TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let head_end = loop {
        let n = socket.read(&mut tmp).await.unwrap();
        assert!(n > 0, "client closed before finishing its request");
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break i + 4;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_lowercase();
    let body_len: usize = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);
    while buf.len() < head_end + body_len {
        let n = socket.read(&mut tmp).await.unwrap();
        assert!(n > 0, "client closed mid-request");
        buf.extend_from_slice(&tmp[..n]);
    }
    head
}

/// The chat requests `server` received, without the check before each chat.
async fn chat_requests(server: &MockServer) -> Vec<wiremock::Request> {
    let mut all = server.received_requests().await.unwrap();
    all.retain(|r| r.url.path() == "/api/chat");
    all
}

const DELTA_LINE: &str =
    "{\"message\":{\"role\":\"assistant\",\"content\":\"Hel\"},\"done\":false}\n";

fn request(model: &str) -> ChatRequest {
    ChatRequest {
        model: model.into(),
        messages: vec![ChatMessage::new(Role::User, "Hello")],
        temperature: None,
        max_tokens: None,
        think: None,
        ..ChatRequest::default()
    }
}

/// Retries without the production delays.
fn fast_retry() -> RetryPolicy {
    RetryPolicy {
        max_attempts: 3,
        base_delay: Duration::from_millis(1),
        max_delay: Duration::from_millis(20),
    }
}

#[tokio::test]
async fn status_reports_version() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/version"))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"version":"0.13.0"}"#))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    assert_eq!(
        p.status().await,
        ProviderStatus::Available {
            version: Some("0.13.0".into())
        }
    );
}

#[tokio::test]
async fn status_unavailable_when_nothing_listens() {
    // Port 9 (discard) is essentially never served on localhost.
    let p = OllamaProvider::new("http://127.0.0.1:9").unwrap();
    assert!(matches!(
        p.status().await,
        ProviderStatus::Unavailable { .. }
    ));
}

#[tokio::test]
async fn lists_models_sorted_with_details() {
    let server = MockServer::start().await;
    let body = r#"{"models":[
        {"name":"qwen3:8b","model":"qwen3:8b","modified_at":"2025-01-01T00:00:00Z","size":5200000000,
         "digest":"x","details":{"format":"gguf","family":"qwen3","families":["qwen3"],
         "parameter_size":"8.2B","quantization_level":"Q4_K_M"}},
        {"name":"llama3.2:latest","model":"llama3.2:latest","size":2019393189,"details":{}}
    ]}"#;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_string(body))
        .mount(&server)
        .await;
    // `/api/show` is not served here, so capabilities stay unknown.
    let models = OllamaProvider::new(&server.uri())
        .unwrap()
        .list_models()
        .await
        .unwrap();
    assert_eq!(models.len(), 2);
    assert_eq!(models[0].capabilities, ModelCapabilities::default());
    assert_eq!(models[0].id, "llama3.2:latest");
    assert_eq!(models[0].display_name, "llama3.2");
    assert_eq!(models[0].family, None);
    assert_eq!(models[1].parameter_size.as_deref(), Some("8.2B"));
    assert_eq!(models[1].quantization.as_deref(), Some("Q4_K_M"));
}

#[tokio::test]
async fn streams_chat_deltas_then_done() {
    let server = MockServer::start().await;
    let ndjson = concat!(
        r#"{"model":"m","created_at":"t","message":{"role":"assistant","content":"Hel"},"done":false}"#,
        "\n",
        r#"{"model":"m","created_at":"t","message":{"role":"assistant","content":"lo"},"done":false}"#,
        "\n",
        r#"{"model":"m","created_at":"t","message":{"role":"assistant","content":""},"done":true,"done_reason":"stop","total_duration":1000000,"prompt_eval_count":3,"eval_count":2,"eval_duration":750000000}"#,
        "\n",
    );
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .and(body_partial_json(serde_json::json!({
            "model": "m",
            "stream": true,
            "messages": [{"role": "user", "content": "Hello"}]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_raw(ndjson, "application/x-ndjson"))
        .mount(&server)
        .await;

    let p = OllamaProvider::new(&server.uri()).unwrap();
    let events: Vec<_> = p.chat(request("m")).await.unwrap().collect().await;
    let events: Vec<ChatEvent> = events.into_iter().map(Result::unwrap).collect();
    assert_eq!(events.len(), 3);
    assert_eq!(
        events[0],
        ChatEvent::Delta {
            content: "Hel".into()
        }
    );
    assert_eq!(
        events[1],
        ChatEvent::Delta {
            content: "lo".into()
        }
    );
    match &events[2] {
        ChatEvent::Done {
            finish_reason,
            usage,
        } => {
            assert_eq!(finish_reason.as_deref(), Some("stop"));
            let usage = usage.as_ref().unwrap();
            assert_eq!(usage.completion_tokens, Some(2));
            assert_eq!(usage.eval_duration_ms, Some(750));
        }
        other => panic!("expected Done, got {other:?}"),
    }
}

#[tokio::test]
async fn truncated_stream_is_an_error() {
    let server = MockServer::start().await;
    let ndjson = concat!(
        r#"{"message":{"role":"assistant","content":"partial"},"done":false}"#,
        "\n"
    );
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(ndjson, "application/x-ndjson"))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let events: Vec<_> = p.chat(request("m")).await.unwrap().collect().await;
    assert_eq!(events.len(), 2);
    assert!(events[0].is_ok());
    assert_eq!(events[1].as_ref().unwrap_err().code(), "invalidResponse");
}

#[tokio::test]
async fn missing_model_maps_to_model_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(
            ResponseTemplate::new(404)
                .set_body_string(r#"{"error":"model \"nope\" not found, try pulling it first"}"#),
        )
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let err = p.chat(request("nope")).await.err().unwrap();
    assert_eq!(err.code(), "modelNotFound");
}

#[tokio::test]
async fn server_error_carries_message() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(
            ResponseTemplate::new(500).set_body_string(r#"{"error":"llama runner crashed"}"#),
        )
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri())
        .unwrap()
        .with_retry_policy(fast_retry());
    let err = p.chat(request("m")).await.err().unwrap();
    assert_eq!(err.code(), "http");
    assert!(err.to_string().contains("llama runner crashed"));
    // 5xx is retryable: three attempts in total.
    assert_eq!(chat_requests(&server).await.len(), 3);
}

#[tokio::test]
async fn invalid_requests_are_rejected_without_network_traffic() {
    let server = MockServer::start().await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    assert_eq!(
        p.chat(request(" ")).await.err().unwrap().code(),
        "invalidRequest"
    );
    let mut empty = request("m");
    empty.messages.clear();
    assert_eq!(p.chat(empty).await.err().unwrap().code(), "invalidRequest");
    let mut hot = request("m");
    hot.temperature = Some(9.0);
    assert_eq!(p.chat(hot).await.err().unwrap().code(), "invalidRequest");
    assert!(server.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn not_found_without_model_wording_is_plain_http() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(404).set_body_string(r#"{"error":"no such route"}"#))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let err = p.chat(request("m")).await.err().unwrap();
    assert_eq!(err.code(), "http");
    assert!(matches!(err, ProviderError::Http { status: 404, .. }));
}

#[tokio::test]
async fn final_chunk_content_is_delivered_before_done() {
    let server = MockServer::start().await;
    let ndjson = concat!(
        r#"{"message":{"role":"assistant","content":"Hel"},"done":false}"#,
        "\n",
        r#"{"message":{"role":"assistant","content":"lo"},"done":true,"done_reason":"stop"}"#,
        "\n",
    );
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(ndjson, "application/x-ndjson"))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let events: Vec<ChatEvent> = p
        .chat(request("m"))
        .await
        .unwrap()
        .map(Result::unwrap)
        .collect()
        .await;
    let text: String = events
        .iter()
        .filter_map(|e| match e {
            ChatEvent::Delta { content } => Some(content.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello");
    assert_eq!(events.len(), 3);
    assert!(matches!(events[2], ChatEvent::Done { .. }));
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let target = MockServer::start().await;
    Mock::given(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&target)
        .await;
    let origin = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(
            ResponseTemplate::new(307)
                .insert_header("location", format!("{}/api/chat", target.uri()).as_str()),
        )
        .mount(&origin)
        .await;
    let p = OllamaProvider::new(&origin.uri()).unwrap();
    let err = p.chat(request("m")).await.err().unwrap();
    assert!(
        matches!(err, ProviderError::Http { status: 307, .. }),
        "{err:?}"
    );
    assert!(target.received_requests().await.unwrap().is_empty());
}

#[tokio::test]
async fn oversized_stream_record_is_rejected() {
    let server = MockServer::start().await;
    // One record of 4 MiB + 1 byte that never ends in a newline.
    let body = vec![b'a'; 4 * 1024 * 1024 + 1];
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/x-ndjson"))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let events: Vec<_> = p.chat(request("m")).await.unwrap().collect().await;
    assert_eq!(events.len(), 1);
    let err = events[0].as_ref().unwrap_err();
    assert_eq!(err.code(), "invalidResponse");
    assert!(err.to_string().contains("exceeds"), "{err}");
}

#[tokio::test]
async fn error_bodies_are_read_with_a_size_cap() {
    let server = MockServer::start().await;
    // Valid JSON, but 200 KiB long. Cut at 64 KiB it no longer parses, so the
    // message falls back to the raw text prefix instead of the inner string.
    let body = format!(r#"{{"error":"{}"}}"#, "e".repeat(200 * 1024));
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(500).set_body_string(body))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri())
        .unwrap()
        .with_retry_policy(RetryPolicy::no_retry());
    let err = p.chat(request("m")).await.err().unwrap();
    let ProviderError::Http { message, .. } = err else {
        panic!("expected Http error");
    };
    assert!(message.starts_with(r#"{"error":"eee"#), "{message}");
    assert!(message.chars().count() <= 300);
}

#[tokio::test]
async fn silent_stream_hits_the_idle_timeout() {
    let url = raw_server(|mut socket| async move {
        let head = "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ntransfer-encoding: chunked\r\n\r\n";
        socket.write_all(head.as_bytes()).await.unwrap();
        let chunk = format!("{:x}\r\n{DELTA_LINE}\r\n", DELTA_LINE.len());
        socket.write_all(chunk.as_bytes()).await.unwrap();
        // Go quiet without closing the connection.
        tokio::time::sleep(TEST_DEADLINE).await;
    })
    .await;
    let p = OllamaProvider::new(&url)
        .unwrap()
        .with_stream_timeouts(Duration::from_secs(10), Duration::from_millis(200));
    let events = tokio::time::timeout(TEST_DEADLINE, async {
        p.chat(request("m"))
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await
    })
    .await
    .expect("idle timeout did not fire");
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(matches!(events[0], Ok(ChatEvent::Delta { .. })));
    let err = events[1].as_ref().unwrap_err();
    assert_eq!(err.code(), "timeout");
    assert!(err.is_retryable());
}

#[tokio::test]
async fn first_chunk_has_its_own_longer_timeout() {
    // Headers arrive at once; the first body bytes only after 400 ms. That is
    // past the idle limit (100 ms) but inside the first-chunk limit (5 s).
    let url = raw_server(|mut socket| async move {
        let head = "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ntransfer-encoding: chunked\r\n\r\n";
        socket.write_all(head.as_bytes()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        let done = "{\"done\":true,\"done_reason\":\"stop\"}\n";
        let chunk = format!("{:x}\r\n{done}\r\n0\r\n\r\n", done.len());
        socket.write_all(chunk.as_bytes()).await.unwrap();
    })
    .await;
    let p = OllamaProvider::new(&url)
        .unwrap()
        .with_stream_timeouts(Duration::from_secs(5), Duration::from_millis(100));
    let events: Vec<_> = p.chat(request("m")).await.unwrap().collect().await;
    assert_eq!(events.len(), 1);
    assert!(
        matches!(events[0], Ok(ChatEvent::Done { .. })),
        "{events:?}"
    );
}

#[tokio::test]
async fn stalled_first_chunk_times_out() {
    let url = raw_server(|mut socket| async move {
        let head = "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ntransfer-encoding: chunked\r\n\r\n";
        socket.write_all(head.as_bytes()).await.unwrap();
        tokio::time::sleep(TEST_DEADLINE).await;
    })
    .await;
    let p = OllamaProvider::new(&url)
        .unwrap()
        .with_stream_timeouts(Duration::from_millis(200), Duration::from_secs(10));
    let events = tokio::time::timeout(TEST_DEADLINE, async {
        p.chat(request("m"))
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await
    })
    .await
    .expect("first-chunk timeout did not fire");
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].as_ref().unwrap_err().code(), "timeout");
}

#[tokio::test]
async fn slow_response_headers_time_out() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(3)))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri())
        .unwrap()
        .with_stream_timeouts(Duration::from_millis(200), Duration::from_secs(10));
    let err = p.chat(request("m")).await.err().unwrap();
    assert_eq!(err.code(), "timeout");
}

#[tokio::test]
async fn mid_stream_disconnect_is_interrupted() {
    let url = raw_server(|mut socket| async move {
        // Promise far more than is delivered, then hang up.
        let head = "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ncontent-length: 100000\r\n\r\n";
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(DELTA_LINE.as_bytes()).await.unwrap();
        socket.flush().await.unwrap();
        drop(socket);
    })
    .await;
    let p = OllamaProvider::new(&url).unwrap();
    let events: Vec<_> = p.chat(request("m")).await.unwrap().collect().await;
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(matches!(events[0], Ok(ChatEvent::Delta { .. })));
    let err = events[1].as_ref().unwrap_err();
    assert_eq!(err.code(), "interrupted");
    assert!(err.is_retryable());
}

const TAGS_TWO_MODELS: &str = r#"{"models":[
    {"name":"vision:latest","size":1,"details":{"family":"gemma3"}},
    {"name":"plain:latest","size":2,"details":{"family":"llama"}},
    {"name":"broken:latest","size":3,"details":{}}
]}"#;

#[tokio::test]
async fn list_models_fills_capabilities_from_api_show() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_string(TAGS_TWO_MODELS))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/show"))
        .and(body_partial_json(
            serde_json::json!({"model": "vision:latest"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"details":{},"capabilities":["completion","vision","tools","thinking"],
                "model_info":{"general.architecture":"gemma3","gemma3.context_length":131072,
                              "tokenizer.ggml.tokens":["a","b"]}}"#,
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/show"))
        .and(body_partial_json(
            serde_json::json!({"model": "plain:latest"}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"capabilities":["completion"],"model_info":{"llama.context_length":4096}}"#,
        ))
        .mount(&server)
        .await;
    // `broken:latest` has no mock: wiremock answers 404 for it.
    let models = OllamaProvider::new(&server.uri())
        .unwrap()
        .list_models()
        .await
        .unwrap();
    assert_eq!(models.len(), 3, "models whose /api/show fails are kept");
    let by_id = |id: &str| models.iter().find(|m| m.id == id).unwrap();

    let vision = &by_id("vision:latest").capabilities;
    assert!(vision.streaming);
    assert_eq!(vision.vision, Some(true));
    assert_eq!(vision.tool_calling, Some(true));
    assert_eq!(vision.reasoning, Some(true));
    assert_eq!(vision.context_window, Some(131_072));

    let plain = &by_id("plain:latest").capabilities;
    assert_eq!(plain.vision, Some(false));
    assert_eq!(plain.tool_calling, Some(false));
    assert_eq!(plain.context_window, Some(4096));

    assert_eq!(
        by_id("broken:latest").capabilities,
        ModelCapabilities::default()
    );
    assert_eq!(by_id("broken:latest").family, None);
}

#[tokio::test]
async fn api_show_runs_with_bounded_concurrency() {
    let server = MockServer::start().await;
    let names: Vec<String> = (0..12).map(|i| format!("m{i:02}:latest")).collect();
    let tags = serde_json::json!({
        "models": names.iter().map(|n| serde_json::json!({"name": n, "details": {}})).collect::<Vec<_>>()
    });
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_json(tags))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/show"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_millis(150))
                .set_body_string(r#"{"capabilities":["completion"]}"#),
        )
        .mount(&server)
        .await;
    let started = std::time::Instant::now();
    let models = OllamaProvider::new(&server.uri())
        .unwrap()
        .list_models()
        .await
        .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(models.len(), 12);
    assert!(models.iter().all(|m| m.capabilities.vision == Some(false)));
    // 12 calls of 150 ms: serial would take 1.8 s, 4 at a time about 0.45 s.
    assert!(elapsed >= Duration::from_millis(400), "{elapsed:?}");
    assert!(elapsed < Duration::from_millis(1500), "{elapsed:?}");
}

#[tokio::test]
async fn max_tokens_is_sent_as_num_predict() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .and(body_partial_json(
            serde_json::json!({"options": {"num_predict": 33}}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            "{\"done\":true,\"done_reason\":\"stop\"}\n",
            "application/x-ndjson",
        ))
        .expect(1)
        .mount(&server)
        .await;
    let mut r = request("m");
    r.max_tokens = Some(33);
    let events: Vec<_> = OllamaProvider::new(&server.uri())
        .unwrap()
        .chat(r)
        .await
        .unwrap()
        .collect()
        .await;
    assert!(matches!(events[0], Ok(ChatEvent::Done { .. })));
}

#[tokio::test]
async fn rate_limit_with_retry_after_is_retried_then_succeeds() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(429).insert_header("retry-after", "0"))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            "{\"done\":true,\"done_reason\":\"stop\"}\n",
            "application/x-ndjson",
        ))
        .mount(&server)
        .await;
    let events: Vec<_> = OllamaProvider::new(&server.uri())
        .unwrap()
        .with_retry_policy(fast_retry())
        .chat(request("m"))
        .await
        .unwrap()
        .collect()
        .await;
    assert!(matches!(events[0], Ok(ChatEvent::Done { .. })));
    assert_eq!(chat_requests(&server).await.len(), 2);
}

#[tokio::test]
async fn auth_failure_is_not_retried() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(401).set_body_string(r#"{"error":"unauthorized"}"#))
        .mount(&server)
        .await;
    let err = OllamaProvider::new(&server.uri())
        .unwrap()
        .with_retry_policy(fast_retry())
        .chat(request("m"))
        .await
        .err()
        .unwrap();
    assert_eq!(err.code(), "auth");
    assert_eq!(chat_requests(&server).await.len(), 1);
}

#[tokio::test]
async fn mid_stream_failure_is_not_replayed() {
    // A body that dies after one delta must not trigger a second request.
    let url = raw_server(|mut socket| async move {
        let head = "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ncontent-length: 100000\r\n\r\n";
        socket.write_all(head.as_bytes()).await.unwrap();
        socket.write_all(DELTA_LINE.as_bytes()).await.unwrap();
        socket.flush().await.unwrap();
    })
    .await;
    let p = OllamaProvider::new(&url)
        .unwrap()
        .with_retry_policy(fast_retry());
    let events: Vec<_> = p.chat(request("m")).await.unwrap().collect().await;
    assert!(matches!(events[0], Ok(ChatEvent::Delta { .. })));
    assert_eq!(events[1].as_ref().unwrap_err().code(), "interrupted");
}

#[tokio::test]
async fn custom_identity_is_reported() {
    let p = OllamaProvider::new("http://127.0.0.1:11434")
        .unwrap()
        .with_identity(
            "ollama-2",
            "Workstation",
            sky_providers::ProviderKind::Remote,
        );
    let info = p.info();
    assert_eq!(info.id, "ollama-2");
    assert_eq!(info.name, "Workstation");
    assert_eq!(info.kind, sky_providers::ProviderKind::Remote);
}

#[tokio::test]
async fn think_true_is_sent_and_thinking_becomes_reasoning() {
    let server = MockServer::start().await;
    let ndjson = concat!(
        r#"{"message":{"role":"assistant","content":"","thinking":"Hmm"},"done":false}"#,
        "\n",
        r#"{"message":{"role":"assistant","content":"","thinking":" ok"},"done":false}"#,
        "\n",
        r#"{"message":{"role":"assistant","content":"Hi"},"done":false}"#,
        "\n",
        r#"{"done":true,"done_reason":"stop"}"#,
        "\n",
    );
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .and(body_partial_json(serde_json::json!({"think": true})))
        .respond_with(ResponseTemplate::new(200).set_body_raw(ndjson, "application/x-ndjson"))
        .expect(1)
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let mut req = request("m");
    req.think = Some(true);
    let events: Vec<_> = p.chat(req).await.unwrap().collect().await;
    let events: Vec<ChatEvent> = events.into_iter().map(Result::unwrap).collect();
    assert_eq!(
        events[..3],
        [
            ChatEvent::Reasoning {
                content: "Hmm".into()
            },
            ChatEvent::Reasoning {
                content: " ok".into()
            },
            ChatEvent::Delta {
                content: "Hi".into()
            },
        ]
    );
    assert!(matches!(events[3], ChatEvent::Done { .. }));
}

#[tokio::test]
async fn think_is_sent_as_chosen_and_omitted_without_a_choice() {
    let server = MockServer::start().await;
    let ndjson = concat!(r#"{"done":true,"done_reason":"stop"}"#, "\n");
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(ndjson, "application/x-ndjson"))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    for think in [None, Some(false)] {
        let mut req = request("m");
        req.think = think;
        let _: Vec<_> = p.chat(req).await.unwrap().collect().await;
    }
    let sent: Vec<_> = chat_requests(&server)
        .await
        .iter()
        .map(|r| {
            let body: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
            body.get("think").cloned()
        })
        .collect();
    assert_eq!(sent, [None, Some(serde_json::json!(false))]);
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
async fn images_are_sent_as_bare_base64_strings_on_the_message() {
    let server = MockServer::start().await;
    let ndjson = concat!(r#"{"done":true,"done_reason":"stop"}"#, "\n");
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(ndjson, "application/x-ndjson"))
        .expect(1)
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let _: Vec<_> = p.chat(image_request("m")).await.unwrap().collect().await;
    let body: serde_json::Value =
        serde_json::from_slice(&chat_requests(&server).await[0].body).unwrap();
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(
        messages[2],
        serde_json::json!({"role": "user", "content": "What is this?", "images": [PNG_B64]})
    );
    // Text-only messages carry no `images` key.
    assert_eq!(
        messages[0],
        serde_json::json!({"role": "user", "content": "Earlier text only"})
    );
}

#[tokio::test]
async fn adjacent_system_messages_are_sent_as_one() {
    let server = MockServer::start().await;
    let ndjson = concat!(r#"{"done":true,"done_reason":"stop"}"#, "\n");
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(ndjson, "application/x-ndjson"))
        .expect(1)
        .mount(&server)
        .await;
    let mut r = request("m");
    r.messages
        .insert(0, ChatMessage::new(Role::System, "Be brief."));
    r.messages
        .insert(1, ChatMessage::new(Role::System, "Answer in English."));
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let _: Vec<_> = p.chat(r).await.unwrap().collect().await;
    let req = &chat_requests(&server).await[0];
    assert_eq!(req.headers["content-type"], "application/json");
    let body: serde_json::Value = serde_json::from_slice(&req.body).unwrap();
    assert_eq!(
        body["messages"],
        serde_json::json!([
            {"role": "system", "content": "Be brief.\n\nAnswer in English."},
            {"role": "user", "content": "Hello"}
        ])
    );
}

#[tokio::test]
async fn runtime_options_become_num_ctx_num_gpu_and_keep_alive() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .and(body_partial_json(serde_json::json!({
            "options": {"num_ctx": 8192, "num_gpu": 0},
            "keep_alive": "600s"
        })))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            "{\"done\":true,\"done_reason\":\"stop\"}\n",
            "application/x-ndjson",
        ))
        .expect(1)
        .mount(&server)
        .await;
    let mut r = request("m");
    r.runtime = Some(RuntimeOptions {
        context: Some(8192),
        gpu_layers: Some(0),
        keep_alive: Some(KeepAlive::Seconds(600)),
    });
    let events: Vec<_> = OllamaProvider::new(&server.uri())
        .unwrap()
        .chat(r)
        .await
        .unwrap()
        .collect()
        .await;
    assert!(matches!(events[0], Ok(ChatEvent::Done { .. })));
}

#[tokio::test]
async fn without_runtime_options_no_options_or_keep_alive_are_sent() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(
            "{\"done\":true,\"done_reason\":\"stop\"}\n",
            "application/x-ndjson",
        ))
        .mount(&server)
        .await;
    let _: Vec<_> = OllamaProvider::new(&server.uri())
        .unwrap()
        .chat(request("m"))
        .await
        .unwrap()
        .collect()
        .await;
    let body: serde_json::Value =
        serde_json::from_slice(&chat_requests(&server).await[0].body).unwrap();
    assert!(body.get("keep_alive").is_none(), "{body}");
    assert!(body.get("options").is_none(), "{body}");
}

#[test]
fn runtime_options_never_come_from_json() {
    let r: ChatRequest = serde_json::from_value(serde_json::json!({
        "model": "m",
        "messages": [{"role": "user", "content": "hi"}],
        "runtime": {"context": 999999}
    }))
    .expect("unknown keys are ignored");
    assert!(r.runtime.is_none());
}

/// `/api/tags` with one installed model and three that run elsewhere: by tag,
/// by tag suffix, and under a local name that points to a remote model.
const MIXED_TAGS: &str = r#"{"models":[
    {"name":"llama3.2:latest","size":2019393189},
    {"name":"gpt-oss:cloud","size":384},
    {"name":"gpt-oss:120b-cloud","size":384},
    {"name":"notes:latest","size":384,"remote_model":"gpt-oss:120b","remote_host":"https://ollama.com:443"}
]}"#;

async fn cloud_server() -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_string(MIXED_TAGS))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/show"))
        .and(body_partial_json(serde_json::json!({"model": "notes"})))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"remote_model":"gpt-oss:120b","remote_host":"https://ollama.com:443","capabilities":["completion"]}"#,
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/chat"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_string("{\"message\":{\"content\":\"x\"},\"done\":true}\n"),
        )
        .mount(&server)
        .await;
    server
}

async fn requested_paths(server: &MockServer) -> Vec<String> {
    server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .map(|r| r.url.path().to_owned())
        .collect()
}

#[tokio::test]
async fn a_local_provider_never_chats_with_cloud_models() {
    let server = cloud_server().await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    for model in ["gpt-oss:cloud", "gpt-oss:120b-cloud", "notes"] {
        let err = p.chat(request(model)).await.err().unwrap();
        assert!(
            matches!(&err, ProviderError::InvalidRequest(m) if m.contains("cloud")),
            "{model}: {err:?}"
        );
    }
    // Only the alias needs a question to the server, and no message leaves.
    assert_eq!(requested_paths(&server).await, ["/api/show"]);
}

#[tokio::test]
async fn a_local_provider_does_not_list_or_pull_cloud_models() {
    let server = cloud_server().await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let ids: Vec<String> = p
        .list_models()
        .await
        .unwrap()
        .into_iter()
        .map(|m| m.id)
        .collect();
    assert_eq!(ids, ["llama3.2:latest"]);
    assert_eq!(requested_paths(&server).await, ["/api/tags", "/api/show"]);

    let manager = p.model_manager().unwrap();
    assert!(matches!(
        manager.pull("gpt-oss:120b-cloud").await,
        Err(ProviderError::InvalidRequest(_))
    ));
}

#[tokio::test]
async fn a_remote_ollama_keeps_its_cloud_models() {
    // Every other host already counts as remote: consent and redaction apply.
    let server = cloud_server().await;
    let p = OllamaProvider::new(&server.uri()).unwrap().with_identity(
        "lan",
        "LAN",
        sky_providers::ProviderKind::Remote,
    );
    assert_eq!(p.list_models().await.unwrap().len(), 4);
    assert!(p.chat(request("gpt-oss:cloud")).await.is_ok());
}

#[tokio::test]
async fn a_chat_stops_when_the_server_cannot_say_where_a_model_runs() {
    for reply in [
        ResponseTemplate::new(500),
        ResponseTemplate::new(200).set_body_string("not json"),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/show"))
            .respond_with(reply)
            .mount(&server)
            .await;
        let p = OllamaProvider::new(&server.uri()).unwrap();
        assert!(p.chat(request("llama3.2")).await.is_err());
        assert!(!requested_paths(&server)
            .await
            .contains(&"/api/chat".to_owned()));
    }
}
