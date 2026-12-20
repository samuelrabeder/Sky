//! A local stand-in for an Ollama server that streams tokens at a fixed rate.
//!
//! Measurements of Sky's own overhead (time to first token, event rate, CPU
//! per token, cancel latency) must not depend on a model, so the server
//! emits a configurable number of tokens with a fixed interval.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Debug, Clone, Copy)]
pub struct MockConfig {
    pub tokens: u32,
    pub interval: Duration,
    /// Delay before the first token (simulated prompt processing).
    pub first_token_delay: Duration,
}

/// Shared record of what the server saw.
#[derive(Debug, Default)]
pub struct MockLog {
    /// When the server noticed that the client went away mid-stream.
    pub disconnected_at: Option<Instant>,
    pub tokens_written: u32,
}

/// Starts the server on an ephemeral loopback port and returns its base URL.
pub async fn start(cfg: MockConfig) -> std::io::Result<(String, Arc<Mutex<MockLog>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let log = Arc::new(Mutex::new(MockLog::default()));
    let log2 = log.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let log = log2.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 64 * 1024];
                let mut len = 0;
                // Read headers and body (bodies are small JSON requests).
                loop {
                    let Ok(n) = sock.read(&mut buf[len..]).await else {
                        return;
                    };
                    if n == 0 {
                        return;
                    }
                    len += n;
                    let text = String::from_utf8_lossy(&buf[..len]);
                    if let Some(h) = text.find("\r\n\r\n") {
                        let cl = text[..h]
                            .lines()
                            .find_map(|l| {
                                let (k, v) = l.split_once(':')?;
                                k.eq_ignore_ascii_case("content-length")
                                    .then(|| v.trim().parse::<usize>().ok())?
                            })
                            .unwrap_or(0);
                        if len >= h + 4 + cl || len == buf.len() {
                            break;
                        }
                    }
                }
                let head = String::from_utf8_lossy(&buf[..len.min(64)]).to_string();
                if !head.starts_with("POST /api/chat") {
                    let body = r#"{"version":"mock"}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                    return;
                }
                let header = "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nConnection: close\r\n\r\n";
                if sock.write_all(header.as_bytes()).await.is_err() {
                    return;
                }
                tokio::time::sleep(cfg.first_token_delay).await;
                for i in 0..cfg.tokens {
                    let line = format!(
                        "{{\"model\":\"mock\",\"message\":{{\"role\":\"assistant\",\"content\":\"tok{i} \"}},\"done\":false}}\n"
                    );
                    if sock.write_all(line.as_bytes()).await.is_err() || sock.flush().await.is_err()
                    {
                        let mut l = log.lock().unwrap_or_else(|e| e.into_inner());
                        l.disconnected_at = Some(Instant::now());
                        return;
                    }
                    log.lock().unwrap_or_else(|e| e.into_inner()).tokens_written = i + 1;
                    tokio::time::sleep(cfg.interval).await;
                }
                let done = format!(
                    "{{\"model\":\"mock\",\"message\":{{\"role\":\"assistant\",\"content\":\"\"}},\"done\":true,\"done_reason\":\"stop\",\"prompt_eval_count\":10,\"eval_count\":{}}}\n",
                    cfg.tokens
                );
                let _ = sock.write_all(done.as_bytes()).await;
                let _ = sock.shutdown().await;
            });
        }
    });
    Ok((format!("http://{addr}"), log))
}
