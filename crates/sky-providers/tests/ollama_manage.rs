//! HTTP-level tests for Ollama model management (`/api/show`, `/api/pull`,
//! `/api/delete`) against mock servers that replay the documented shapes.

use std::time::Duration;

use futures_util::StreamExt;
use sky_providers::ollama::OllamaProvider;
use sky_providers::{
    build_provider, ModelManager, Provider, ProviderConfig, ProviderError, PullEvent,
};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const SHOW_BODY: &str = r##"{
  "modelfile": "# Modelfile",
  "parameters": "stop \"<|end|>\"",
  "template": "{{ .Prompt }}",
  "licenses": ["MIT License\nfirst", "second license"],
  "details": {"parent_model":"","format":"gguf","family":"llama","families":["llama","clip"],
              "parameter_size":"8.0B","quantization_level":"Q4_0"},
  "model_info": {"general.architecture":"llama","llama.context_length":8192,
                 "tokenizer.ggml.tokens":["a","b"]},
  "capabilities": ["completion","vision","tools"],
  "modified_at": "2025-03-04T05:06:07.123456789Z"
}"##;

const TAGS_BODY: &str = r#"{"models":[
  {"name":"other:latest","size":1,"details":{}},
  {"name":"llama3:8b","modified_at":"2020-01-01T00:00:00Z","size":4661224676,"details":{}}
]}"#;

fn ndjson(lines: &[&str]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

async fn mount_show(server: &MockServer) {
    Mock::given(method("POST"))
        .and(path("/api/show"))
        .and(body_json(serde_json::json!({"model": "llama3:8b"})))
        .respond_with(ResponseTemplate::new(200).set_body_string(SHOW_BODY))
        .mount(server)
        .await;
}

async fn pull_events(p: &OllamaProvider, model: &str) -> Vec<Result<PullEvent, ProviderError>> {
    p.pull(model).await.unwrap().collect().await
}

#[tokio::test]
async fn details_maps_show_and_tags() {
    let server = MockServer::start().await;
    mount_show(&server).await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(200).set_body_string(TAGS_BODY))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let d = p.details("llama3:8b").await.unwrap();
    assert_eq!(d.id, "llama3:8b");
    assert_eq!(d.family.as_deref(), Some("llama"));
    assert_eq!(d.families, ["llama", "clip"]);
    assert_eq!(d.parameter_size.as_deref(), Some("8.0B"));
    assert_eq!(d.quantization.as_deref(), Some("Q4_0"));
    assert_eq!(d.format.as_deref(), Some("gguf"));
    assert_eq!(d.size_bytes, Some(4_661_224_676));
    assert_eq!(
        d.modified_at.as_deref(),
        Some("2025-03-04T05:06:07.123456789Z")
    );
    assert_eq!(d.capabilities.vision, Some(true));
    assert_eq!(d.capabilities.tool_calling, Some(true));
    assert_eq!(d.capabilities.reasoning, Some(false));
    assert_eq!(d.capabilities.context_window, Some(8192));
    assert_eq!(
        d.license.as_deref(),
        Some("MIT License\nfirst\nsecond license")
    );
}

#[tokio::test]
async fn details_survive_a_missing_model_list_and_cut_long_licenses() {
    let server = MockServer::start().await;
    let long = "x".repeat(5000);
    let body = serde_json::json!({"license": long, "details": {}, "capabilities": ["completion"]});
    Mock::given(method("POST"))
        .and(path("/api/show"))
        .respond_with(ResponseTemplate::new(200).set_body_json(body))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/tags"))
        .respond_with(ResponseTemplate::new(500))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let d = p.details("m").await.unwrap();
    assert_eq!(d.size_bytes, None);
    assert_eq!(d.modified_at, None);
    assert_eq!(d.family, None);
    assert!(d.families.is_empty());
    assert_eq!(d.license.as_deref().map(str::len), Some(2000));
}

#[tokio::test]
async fn details_of_a_missing_model_is_model_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/show"))
        .respond_with(
            ResponseTemplate::new(404).set_body_string(r#"{"error":"model 'nope' not found"}"#),
        )
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let err = p.details("nope").await.unwrap_err();
    assert_eq!(err.code(), "modelNotFound", "{err}");
}

#[tokio::test]
async fn pull_streams_progress_then_done() {
    let server = MockServer::start().await;
    let body = ndjson(&[
        r#"{"status":"pulling manifest"}"#,
        r#"{"status":"pulling abc123","digest":"sha256:abc123","total":2000}"#,
        r#"{"status":"pulling abc123","digest":"sha256:abc123","total":2000,"completed":500}"#,
        r#"{"status":"verifying sha256 digest"}"#,
        r#"{"status":"writing manifest"}"#,
        r#"{"status":"success"}"#,
    ]);
    Mock::given(method("POST"))
        .and(path("/api/pull"))
        .and(body_json(
            serde_json::json!({"model": "llama3:8b", "stream": true}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/x-ndjson"))
        .expect(1)
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let events: Vec<PullEvent> = pull_events(&p, "llama3:8b")
        .await
        .into_iter()
        .map(Result::unwrap)
        .collect();
    assert_eq!(events.len(), 6);
    assert_eq!(
        events[0],
        PullEvent::Progress {
            status: "pulling manifest".into(),
            digest: None,
            total: None,
            completed: None
        }
    );
    assert_eq!(
        events[1],
        PullEvent::Progress {
            status: "pulling abc123".into(),
            digest: Some("sha256:abc123".into()),
            total: Some(2000),
            completed: None
        }
    );
    assert_eq!(
        events[2],
        PullEvent::Progress {
            status: "pulling abc123".into(),
            digest: Some("sha256:abc123".into()),
            total: Some(2000),
            completed: Some(500)
        }
    );
    assert_eq!(events[5], PullEvent::Done);
}

#[tokio::test]
async fn pull_error_record_becomes_an_upstream_error_and_ends_the_stream() {
    let server = MockServer::start().await;
    let body = ndjson(&[
        r#"{"status":"pulling manifest"}"#,
        r#"{"error":"pull model manifest: file does not exist"}"#,
        r#"{"status":"never reached"}"#,
    ]);
    Mock::given(method("POST"))
        .and(path("/api/pull"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/x-ndjson"))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let events = pull_events(&p, "ghost").await;
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(events[0].is_ok());
    let err = events[1].as_ref().unwrap_err();
    assert_eq!(err.code(), "upstream");
    assert!(err.to_string().contains("file does not exist"));
}

#[tokio::test]
async fn pull_http_errors_are_reported_before_streaming() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/pull"))
        .respond_with(ResponseTemplate::new(500).set_body_string(r#"{"error":"disk full"}"#))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let Err(err) = p.pull("m").await else {
        panic!("expected an error")
    };
    assert_eq!(err.code(), "http");
    assert!(err.to_string().contains("disk full"));
}

#[tokio::test]
async fn truncated_pull_stream_is_an_error() {
    let server = MockServer::start().await;
    let body = ndjson(&[
        r#"{"status":"pulling manifest"}"#,
        r#"{"status":"pulling abc","digest":"sha256:abc","total":10,"completed":5}"#,
    ]);
    Mock::given(method("POST"))
        .and(path("/api/pull"))
        .respond_with(ResponseTemplate::new(200).set_body_raw(body, "application/x-ndjson"))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let events = pull_events(&p, "m").await;
    assert_eq!(events.len(), 3, "{events:?}");
    let err = events[2].as_ref().unwrap_err();
    assert_eq!(err.code(), "invalidResponse");
    assert!(err.to_string().contains("before completion"));
}

#[tokio::test]
async fn garbage_pull_record_is_an_invalid_response() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/pull"))
        .respond_with(ResponseTemplate::new(200).set_body_raw("not json\n", "application/x-ndjson"))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let events = pull_events(&p, "m").await;
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].as_ref().unwrap_err().code(), "invalidResponse");
}

/// Serves one pull that sends a progress record and then goes silent;
/// reports on `closed` once the client hangs up.
async fn silent_pull_server() -> (String, tokio::sync::oneshot::Receiver<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        // Read the request head and body (one small JSON line).
        let mut buf = vec![0u8; 4096];
        let mut seen = Vec::new();
        loop {
            let n = socket.read(&mut buf).await.unwrap();
            seen.extend_from_slice(&buf[..n]);
            if seen.ends_with(b"}") || n == 0 {
                break;
            }
        }
        let record = "{\"status\":\"pulling manifest\"}\n";
        let head = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/x-ndjson\r\ntransfer-encoding: chunked\r\n\r\n{:x}\r\n{record}\r\n",
            record.len()
        );
        socket.write_all(head.as_bytes()).await.unwrap();
        // Wait for the client to close the connection.
        loop {
            match socket.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(_) => {}
            }
        }
        let _ = tx.send(());
    });
    (url, rx)
}

#[tokio::test]
async fn dropping_the_pull_stream_closes_the_connection() {
    let (url, closed) = silent_pull_server().await;
    let p = OllamaProvider::new(&url).unwrap();
    let mut stream = p.pull("m").await.unwrap();
    let first = stream.next().await.unwrap().unwrap();
    assert!(matches!(first, PullEvent::Progress { .. }));
    drop(stream);
    tokio::time::timeout(Duration::from_secs(10), closed)
        .await
        .expect("server did not see the connection close")
        .unwrap();
}

#[tokio::test]
async fn silent_pull_hits_the_idle_timeout() {
    let (url, _closed) = silent_pull_server().await;
    let p = OllamaProvider::new(&url)
        .unwrap()
        .with_stream_timeouts(Duration::from_secs(5), Duration::from_secs(60))
        .with_pull_idle_timeout(Duration::from_millis(150));
    let events = tokio::time::timeout(Duration::from_secs(10), pull_events(&p, "m"))
        .await
        .unwrap();
    assert_eq!(events.len(), 2, "{events:?}");
    assert_eq!(events[1].as_ref().unwrap_err().code(), "timeout");
}

#[test]
fn pull_idle_timeout_defaults_to_five_minutes_and_is_separate_from_chat() {
    use sky_providers::ollama::{DEFAULT_IDLE_TIMEOUT, DEFAULT_PULL_IDLE_TIMEOUT};
    assert_eq!(DEFAULT_PULL_IDLE_TIMEOUT, Duration::from_secs(300));
    assert!(DEFAULT_PULL_IDLE_TIMEOUT > DEFAULT_IDLE_TIMEOUT);
    assert_eq!(DEFAULT_IDLE_TIMEOUT, Duration::from_secs(60));
}

#[tokio::test]
async fn delete_sends_the_model_in_the_body() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/api/delete"))
        .and(body_json(serde_json::json!({"model": "llama3:8b"})))
        .respond_with(ResponseTemplate::new(200))
        .expect(1)
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    p.delete("llama3:8b").await.unwrap();
}

#[tokio::test]
async fn deleting_a_missing_model_is_model_not_found() {
    let server = MockServer::start().await;
    Mock::given(method("DELETE"))
        .and(path("/api/delete"))
        .respond_with(
            ResponseTemplate::new(404).set_body_string(r#"{"error":"model 'gone' not found"}"#),
        )
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let err = p.delete("gone").await.unwrap_err();
    assert_eq!(err.code(), "modelNotFound", "{err}");
}

#[tokio::test]
async fn invalid_names_never_reach_the_network() {
    // Nothing listens here: a request would fail as `unreachable`.
    let p = OllamaProvider::new("http://127.0.0.1:9").unwrap();
    for bad in [
        "",
        "/etc/passwd",
        "-rf",
        "a..b",
        "has space",
        "semi;colon",
        "a?b=c",
        "line\nbreak",
        &"x".repeat(201),
    ] {
        let err = p.details(bad).await.unwrap_err();
        assert_eq!(err.code(), "invalidRequest", "details {bad:?}");
        let err = p.delete(bad).await.unwrap_err();
        assert_eq!(err.code(), "invalidRequest", "delete {bad:?}");
        let Err(err) = p.pull(bad).await else {
            panic!("pull accepted {bad:?}")
        };
        assert_eq!(err.code(), "invalidRequest", "pull {bad:?}");
    }
}

#[tokio::test]
async fn unreachable_server_hints_that_ollama_is_not_running() {
    let p = OllamaProvider::new("http://127.0.0.1:9").unwrap();
    let err = p.delete("m").await.unwrap_err();
    assert_eq!(err.code(), "unreachable");
    assert!(err.to_string().contains("is Ollama running"));
}

#[test]
fn only_ollama_offers_a_model_manager() {
    let ollama = OllamaProvider::new("http://127.0.0.1:11434").unwrap();
    assert!(ollama.model_manager().is_some());
    for preset in ["lmStudio", "llamaCpp"] {
        let config = ProviderConfig {
            id: "x".into(),
            preset: preset.into(),
            name: String::new(),
            base_url: None,
        };
        let provider = build_provider(&config, None).unwrap();
        assert!(provider.model_manager().is_none(), "{preset}");
    }
}

#[tokio::test]
async fn details_report_the_text_model_architecture() {
    let server = MockServer::start().await;
    // A vision model: the `.vision.*` entries must not be read as the text
    // model's shape, and per-layer arrays are ignored.
    Mock::given(method("POST"))
        .and(path("/api/show"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"details":{},"capabilities":["completion"],
                "model_info":{"general.architecture":"gemma3",
                  "gemma3.vision.block_count":27,"gemma3.vision.attention.head_count":16,
                  "gemma3.block_count":34,"gemma3.attention.head_count":8,
                  "gemma3.attention.head_count_kv":4,"gemma3.attention.key_length":256,
                  "gemma3.embedding_length":2560,"gemma3.context_length":131072}}"#,
        ))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let arch = p.details("gemma3:4b").await.unwrap().architecture.unwrap();
    assert_eq!(
        (
            arch.layers,
            arch.kv_heads,
            arch.head_dim,
            arch.context_length
        ),
        (34, 4, 256, 131_072)
    );
}

#[tokio::test]
async fn details_without_a_full_shape_have_no_architecture() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/api/show"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"model_info":{"general.architecture":"llama","llama.block_count":32,
                "llama.attention.head_count":[32,32],"llama.context_length":8192}}"#,
        ))
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    assert_eq!(p.details("m").await.unwrap().architecture, None);
}

#[tokio::test]
async fn loaded_lists_models_in_memory_and_unload_sends_keep_alive_zero() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/ps"))
        .respond_with(ResponseTemplate::new(200).set_body_string(
            r#"{"models":[{"name":"qwen3:8b","model":"qwen3:8b","size":6000,"size_vram":4000,
                "expires_at":"2026-12-20T10:00:00Z"},{"model":"odd","size":10,"size_vram":99}]}"#,
        ))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/generate"))
        .and(body_json(
            serde_json::json!({"model": "qwen3:8b", "keep_alive": 0}),
        ))
        .respond_with(ResponseTemplate::new(200).set_body_string(r#"{"done":true}"#))
        .expect(1)
        .mount(&server)
        .await;
    let p = OllamaProvider::new(&server.uri()).unwrap();
    let loaded = p.loaded().await.unwrap();
    assert_eq!(loaded.len(), 2);
    assert_eq!(
        (
            loaded[0].id.as_str(),
            loaded[0].size_bytes,
            loaded[0].vram_bytes
        ),
        ("qwen3:8b", 6000, 4000)
    );
    // VRAM never exceeds the total.
    assert_eq!((loaded[1].id.as_str(), loaded[1].vram_bytes), ("odd", 10));
    p.unload("qwen3:8b").await.unwrap();
    assert!(p.unload("bad name\n").await.is_err());
}
