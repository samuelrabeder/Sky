//! Downloads against a local server.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};
use sky_assets::{Asset, AssetError, AssetFile, Downloader, Phase, Progress};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, ResponseTemplate};

fn leak<T>(value: T) -> &'static T {
    Box::leak(Box::new(value))
}

fn sha(bytes: &[u8]) -> &'static str {
    let digest = Sha256::digest(bytes);
    leak(
        digest
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
    )
}

fn asset(base: &str, files: &[(&'static str, &[u8])]) -> Asset {
    let files: Vec<AssetFile> = files
        .iter()
        .map(|(name, bytes)| AssetFile {
            path: name,
            url: leak(format!("{base}/{name}")),
            sha256: sha(bytes),
            size: bytes.len() as u64,
        })
        .collect();
    Asset {
        id: "test",
        files: leak(files),
        credits: &[],
    }
}

fn content(n: usize) -> Vec<u8> {
    (0..n).map(|i| (i * 7 % 251) as u8).collect()
}

fn downloader() -> Downloader {
    Downloader::new()
        .unwrap()
        .with_retry_delay(Duration::from_millis(1))
}

async fn install(asset: &Asset, dir: &Path) -> Result<Vec<Progress>, AssetError> {
    let mut seen = Vec::new();
    downloader().install(asset, dir, |p| seen.push(p)).await?;
    Ok(seen)
}

/// Serves `bytes` with ranges, like the real servers do.
async fn serve(server: &MockServer, name: &str, bytes: Vec<u8>) {
    Mock::given(method("GET"))
        .and(path(format!("/{name}")))
        .respond_with(move |r: &Request| {
            let start = r
                .headers
                .get("range")
                .and_then(|v| v.to_str().ok()?.strip_prefix("bytes=")?.strip_suffix('-'))
                .and_then(|v| v.parse::<usize>().ok());
            match start {
                Some(s) => ResponseTemplate::new(206)
                    .insert_header(
                        "content-range",
                        format!("bytes {s}-{}/{}", bytes.len() - 1, bytes.len()),
                    )
                    .set_body_bytes(&bytes[s..]),
                None => ResponseTemplate::new(200).set_body_bytes(bytes.clone()),
            }
        })
        .mount(server)
        .await;
}

fn files_below(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().into_string().unwrap();
        if e.path().is_dir() {
            out.push(format!("{name}/"));
            out.extend(
                files_below(&e.path())
                    .into_iter()
                    .map(|f| format!("{name}/{f}")),
            );
        } else {
            out.push(name);
        }
    }
    out.sort();
    out
}

#[tokio::test]
async fn files_are_installed_with_progress_and_nothing_else_is_left() {
    let server = MockServer::start().await;
    let (a, b) = (content(1000), content(70_000));
    serve(&server, "vad.onnx", a.clone()).await;
    serve(&server, "model/encoder.onnx", b.clone()).await;
    let asset = asset(
        &server.uri(),
        &[("vad.onnx", &a), ("model/encoder.onnx", &b)],
    );
    let dir = tempfile::tempdir().unwrap();
    let models = dir.path().join("models");
    assert!(!asset.is_installed(&models));
    assert_eq!(asset.bytes_present(&models), 0);

    let seen = install(&asset, &models).await.unwrap();
    assert!(asset.is_installed(&models));
    assert_eq!(asset.bytes_present(&models), 71_000);
    assert_eq!(std::fs::read(models.join("model/encoder.onnx")).unwrap(), b);
    assert_eq!(
        files_below(&models),
        ["model/", "model/encoder.onnx", "vad.onnx"]
    );
    assert!(seen.windows(2).all(|w| w[0].completed <= w[1].completed));
    assert!(seen.iter().all(|p| p.total == 71_000));
    assert_eq!(seen.last().unwrap().completed, 71_000);

    // Again: everything is checked, nothing is fetched.
    let requests = server.received_requests().await.unwrap().len();
    let seen = install(&asset, &models).await.unwrap();
    assert!(seen.iter().all(|p| p.phase == Phase::Checking));
    assert_eq!(server.received_requests().await.unwrap().len(), requests);
}

#[tokio::test]
async fn a_damaged_file_is_replaced() {
    let server = MockServer::start().await;
    let good = content(500);
    serve(&server, "a", good.clone()).await;
    let asset = asset(&server.uri(), &[("a", &good)]);
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("a"), vec![0; 500]).unwrap();
    assert!(asset.is_installed(dir.path()), "the size alone looks right");
    install(&asset, dir.path()).await.unwrap();
    assert_eq!(std::fs::read(dir.path().join("a")).unwrap(), good);
}

#[tokio::test]
async fn an_interrupted_download_continues() {
    let server = MockServer::start().await;
    let bytes = content(5000);
    serve(&server, "a", bytes.clone()).await;
    let asset = asset(&server.uri(), &[("a", &bytes)]);
    let dir = tempfile::tempdir().unwrap();
    let partial = dir.path().join(".partial").join(asset.files[0].sha256);
    std::fs::create_dir_all(partial.parent().unwrap()).unwrap();
    std::fs::write(&partial, &bytes[..2000]).unwrap();
    assert_eq!(asset.bytes_present(dir.path()), 2000);

    install(&asset, dir.path()).await.unwrap();
    assert_eq!(std::fs::read(dir.path().join("a")).unwrap(), bytes);
    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].headers["range"], "bytes=2000-");
    assert!(!dir.path().join(".partial").exists());
}

#[tokio::test]
async fn a_server_without_ranges_starts_again() {
    let server = MockServer::start().await;
    let bytes = content(5000);
    Mock::given(method("GET"))
        .respond_with(ResponseTemplate::new(200).set_body_bytes(bytes.clone()))
        .mount(&server)
        .await;
    let asset = asset(&server.uri(), &[("a", &bytes)]);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".partial")).unwrap();
    std::fs::write(
        dir.path().join(".partial").join(asset.files[0].sha256),
        &bytes[..2000],
    )
    .unwrap();
    install(&asset, dir.path()).await.unwrap();
    assert_eq!(std::fs::read(dir.path().join("a")).unwrap(), bytes);
}

#[tokio::test]
async fn a_damaged_beginning_is_found_and_the_next_try_works() {
    let server = MockServer::start().await;
    let bytes = content(5000);
    serve(&server, "a", bytes.clone()).await;
    let asset = asset(&server.uri(), &[("a", &bytes)]);
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(".partial")).unwrap();
    std::fs::write(
        dir.path().join(".partial").join(asset.files[0].sha256),
        vec![9; 2000],
    )
    .unwrap();
    let e = install(&asset, dir.path()).await.unwrap_err();
    assert!(matches!(e, AssetError::Checksum("a")), "{e}");
    assert!(!dir.path().join("a").exists());
    assert_eq!(asset.bytes_present(dir.path()), 0);
    install(&asset, dir.path()).await.unwrap();
}

#[tokio::test]
async fn a_wrong_file_never_gets_its_final_name() {
    for served in [content(499), content(501), vec![1; 500]] {
        let server = MockServer::start().await;
        let wanted = vec![2; 500];
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(served))
            .mount(&server)
            .await;
        let asset = asset(&server.uri(), &[("a", &wanted)]);
        let dir = tempfile::tempdir().unwrap();
        assert!(install(&asset, dir.path()).await.is_err());
        assert!(!dir.path().join("a").exists());
    }
}

#[tokio::test]
async fn errors_that_pass_are_retried_and_others_are_not() {
    for (status, tries) in [(503, 4), (404, 1), (403, 1)] {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;
        let asset = asset(&server.uri(), &[("a", b"x")]);
        let dir = tempfile::tempdir().unwrap();
        let e = install(&asset, dir.path()).await.unwrap_err();
        assert!(matches!(e, AssetError::Status(s) if s == status), "{e}");
        let n = server.received_requests().await.unwrap().len();
        assert_eq!(n, tries, "{status}");
    }
}

/// A server that hangs up after 1000 bytes each time. More interruptions than
/// the limit for idle attempts are fine as long as data arrives.
#[tokio::test]
async fn a_connection_that_keeps_breaking_still_finishes() {
    let bytes = Arc::new(content(9500));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let connections = Arc::new(AtomicUsize::new(0));
    let (served, count) = (bytes.clone(), connections.clone());
    tokio::spawn(async move {
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            count.fetch_add(1, Ordering::SeqCst);
            let mut request = Vec::new();
            while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                let mut buffer = [0; 1024];
                let n = socket.read(&mut buffer).await.unwrap();
                request.extend_from_slice(&buffer[..n]);
            }
            let request = String::from_utf8(request).unwrap().to_ascii_lowercase();
            let start = request
                .split("range: bytes=")
                .nth(1)
                .map_or(0, |r| r.split('-').next().unwrap().parse().unwrap());
            let (status, end) = (if start == 0 { 200 } else { 206 }, served.len());
            let head = format!(
                "HTTP/1.1 {status} OK\r\ncontent-length: {}\r\ncontent-range: bytes {start}-{}/{end}\r\n\r\n",
                end - start,
                end - 1
            );
            socket.write_all(head.as_bytes()).await.unwrap();
            let stop = (start + 1000).min(end);
            socket.write_all(&served[start..stop]).await.unwrap();
            socket.shutdown().await.unwrap();
        }
    });
    let asset = asset(&base, &[("a", &bytes)]);
    let dir = tempfile::tempdir().unwrap();
    install(&asset, dir.path()).await.unwrap();
    assert_eq!(std::fs::read(dir.path().join("a")).unwrap(), *bytes);
    assert_eq!(connections.load(Ordering::SeqCst), 10);
}

#[tokio::test]
async fn redirects_are_followed_but_not_to_open_lines() {
    let server = MockServer::start().await;
    serve(&server, "real", b"hello".to_vec()).await;
    let ask = |to: String| {
        Mock::given(method("GET"))
            .and(path("/a"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", to))
            .up_to_n_times(1)
    };
    let asset = asset(&server.uri(), &[("a", b"hello")]);
    let dir = tempfile::tempdir().unwrap();
    ask(format!("{}/real", server.uri())).mount(&server).await;
    install(&asset, dir.path()).await.unwrap();

    asset.remove(dir.path()).unwrap();
    server.reset().await;
    Mock::given(path("/a"))
        .respond_with(
            ResponseTemplate::new(302)
                .insert_header("location", "http://example.invalid/a?signature=secret"),
        )
        .mount(&server)
        .await;
    let e = install(&asset, dir.path()).await.unwrap_err();
    assert!(matches!(e, AssetError::Network(_)));
    assert!(!e.to_string().contains("secret"), "{e}");
}

#[tokio::test]
async fn stopping_keeps_what_has_arrived() {
    let server = MockServer::start().await;
    let (a, b) = (content(3000), content(100));
    serve(&server, "a", a.clone()).await;
    Mock::given(path("/b"))
        .respond_with(ResponseTemplate::new(200).set_delay(Duration::from_secs(60)))
        .mount(&server)
        .await;
    let asset = asset(&server.uri(), &[("a", &a), ("b", &b)]);
    let dir = tempfile::tempdir().unwrap();
    let running = install(&asset, dir.path());
    assert!(tokio::time::timeout(Duration::from_secs(2), running)
        .await
        .is_err());
    assert_eq!(asset.bytes_present(dir.path()), 3000);
    assert!(!asset.is_installed(dir.path()));
}

#[test]
fn removing_leaves_other_files_alone() {
    let dir = tempfile::tempdir().unwrap();
    let asset = asset(
        "http://127.0.0.1",
        &[("m/a", b"1"), ("m/b", b"2"), ("c", b"3")],
    );
    std::fs::create_dir(dir.path().join("m")).unwrap();
    std::fs::create_dir(dir.path().join(".partial")).unwrap();
    std::fs::write(dir.path().join("m/a"), b"1").unwrap();
    std::fs::write(dir.path().join("c"), b"3").unwrap();
    std::fs::write(dir.path().join("mine.txt"), b"4").unwrap();
    std::fs::write(dir.path().join(".partial").join(asset.files[1].sha256), b"").unwrap();
    asset.remove(dir.path()).unwrap();
    assert_eq!(files_below(dir.path()), ["mine.txt"]);
    asset.remove(dir.path()).unwrap();
}

/// Opt-in, needs the network and about 700 MB: downloads the real speech
/// model into `SKY_ASSETS_LIVE_DIR`.
#[tokio::test]
#[ignore = "downloads about 670 MB; set SKY_ASSETS_LIVE_DIR"]
async fn the_real_speech_model_installs() {
    let dir = std::env::var_os("SKY_ASSETS_LIVE_DIR").expect("SKY_ASSETS_LIVE_DIR");
    let dir = Path::new(&dir);
    downloader()
        .install(&sky_assets::SPEECH_MODEL, dir, |_| {})
        .await
        .unwrap();
    assert!(sky_assets::SPEECH_MODEL.is_installed(dir));
}
