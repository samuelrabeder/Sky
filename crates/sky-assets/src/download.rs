//! Fetching and checking files.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use reqwest::header::{CONTENT_RANGE, RANGE};
use reqwest::{redirect, Client, Response, StatusCode};
use serde::Serialize;
use sha2::{Digest, Sha256};
use url::{Host, Url};

use crate::{file_len, Asset, AssetError, AssetFile};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Longest silence on an open connection.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 5;
/// Attempts in a row that bring no new data before giving up.
const MAX_IDLE_ATTEMPTS: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    Downloading,
    /// Reading files that are already there.
    Checking,
}

/// Bytes of the whole asset that are in place, out of all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub phase: Phase,
    pub completed: u64,
    pub total: u64,
}

pub struct Downloader {
    client: Client,
    retry_delay: Duration,
}

impl Downloader {
    pub fn new() -> Result<Self, AssetError> {
        let client = Client::builder()
            .user_agent("sky-assets")
            .connect_timeout(CONNECT_TIMEOUT)
            .read_timeout(READ_TIMEOUT)
            .redirect(redirect::Policy::custom(|attempt| {
                if attempt.previous().len() > MAX_REDIRECTS {
                    return attempt.error("too many redirects");
                }
                // A server may move us elsewhere, but not to an open line.
                let from_https = attempt.previous().iter().any(|u| u.scheme() == "https");
                let ok =
                    attempt.url().scheme() == "https" || (!from_https && allowed(attempt.url()));
                if ok {
                    attempt.follow()
                } else {
                    attempt.error("redirected to an address that is not allowed")
                }
            }))
            .build()
            .map_err(network)?;
        Ok(Self {
            client,
            retry_delay: Duration::from_secs(1),
        })
    }

    /// Waits this long after the first failed attempt, then twice as long
    /// each time. The default is one second.
    pub fn with_retry_delay(mut self, delay: Duration) -> Self {
        self.retry_delay = delay;
        self
    }

    /// Brings every file of `asset` into `dir` and checks it. Files that are
    /// there and intact are kept, damaged ones are replaced.
    ///
    /// Dropping the future stops the download; what has arrived stays and the
    /// next call continues with it. Run at most one installation per folder.
    pub async fn install(
        &self,
        asset: &Asset,
        dir: &Path,
        mut progress: impl FnMut(Progress),
    ) -> Result<(), AssetError> {
        let total = asset.size();
        let mut before = 0;
        for file in asset.files {
            let mut report = |phase, done: u64| {
                progress(Progress {
                    phase,
                    completed: before + done.min(file.size),
                    total,
                });
            };
            let target = file.target(dir);
            let mut intact = false;
            if file_len(&target) == Some(file.size) {
                report(Phase::Checking, 0);
                intact = hex(hash_file(&target).await?.1) == file.sha256;
            }
            if !intact {
                self.fetch(file, dir, &mut report).await?;
            }
            before += file.size;
        }
        progress(Progress {
            phase: Phase::Checking,
            completed: total,
            total,
        });
        // Empty now; anything left belongs to an older version of a file.
        let _ = std::fs::remove_dir(dir.join(crate::PARTIAL_DIR));
        Ok(())
    }

    async fn fetch(
        &self,
        file: &AssetFile,
        dir: &Path,
        report: &mut impl FnMut(Phase, u64),
    ) -> Result<(), AssetError> {
        let url = Url::parse(file.url).map_err(|_| AssetError::Address)?;
        if !allowed(&url) {
            return Err(AssetError::Address);
        }
        let target = file.target(dir);
        let partial = file.partial(dir);
        for path in [&target, &partial] {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let mut part = Part::open(&partial, file.size, report).await?;
        let mut idle = 0;
        while part.len < file.size {
            let had = part.len;
            report(Phase::Downloading, part.len);
            match self.attempt(&url, &mut part, file.size, report).await {
                Ok(()) => {}
                Err(e) if !can_retry(&e) => return Err(e),
                Err(e) => {
                    idle = if part.len > had { 0 } else { idle + 1 };
                    if idle >= MAX_IDLE_ATTEMPTS {
                        return Err(e);
                    }
                    tokio::time::sleep(self.retry_delay * 2u32.pow(idle)).await;
                }
            }
        }

        let Part {
            file: handle, hash, ..
        } = part;
        // Takes seconds for a large file on a slow disk.
        tokio::task::spawn_blocking(move || handle.sync_all())
            .await
            .map_err(io::Error::other)??;
        if hex(hash.finalize().into()) != file.sha256 {
            std::fs::remove_file(&partial)?;
            return Err(AssetError::Checksum(file.path));
        }
        std::fs::rename(&partial, &target)?;
        Ok(())
    }

    /// One request, continuing after what is there.
    async fn attempt(
        &self,
        url: &Url,
        part: &mut Part,
        size: u64,
        report: &mut impl FnMut(Phase, u64),
    ) -> Result<(), AssetError> {
        let mut request = self.client.get(url.clone());
        if part.len > 0 {
            request = request.header(RANGE, format!("bytes={}-", part.len));
        }
        let response = request.send().await.map_err(network)?;
        match response.status() {
            StatusCode::OK => part.restart()?,
            StatusCode::PARTIAL_CONTENT if range_start(&response) == Some(part.len) => {}
            // Not the part that was asked for: start again without a range.
            StatusCode::PARTIAL_CONTENT | StatusCode::RANGE_NOT_SATISFIABLE if part.len > 0 => {
                part.restart()?;
                return Err(AssetError::Network("the answer does not fit".into()));
            }
            status => return Err(AssetError::Status(status.as_u16())),
        }
        let mut body = response.bytes_stream();
        while let Some(chunk) = body.next().await {
            let chunk = chunk.map_err(network)?;
            // Never more than announced in the catalogue, whatever arrives;
            // a file that is really longer then fails the checksum.
            let room = usize::try_from(size - part.len).unwrap_or(usize::MAX);
            part.append(&chunk[..chunk.len().min(room)])?;
            report(Phase::Downloading, part.len);
            if part.len == size {
                return Ok(());
            }
        }
        Err(AssetError::Network("the connection ended early".into()))
    }
}

/// An unfinished file and the checksum of what it holds so far.
struct Part {
    file: File,
    len: u64,
    hash: Sha256,
}

impl Part {
    async fn open(
        path: &Path,
        size: u64,
        report: &mut impl FnMut(Phase, u64),
    ) -> Result<Self, AssetError> {
        let mut hash = Sha256::new();
        let mut len = file_len(path).unwrap_or(0);
        if len > size {
            std::fs::remove_file(path)?;
            len = 0;
        }
        if len > 0 {
            report(Phase::Checking, 0);
            (hash, _) = hash_file(path).await?;
        }
        // Not `append`: on Windows such a file cannot be emptied again.
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .open(path)?;
        file.seek(SeekFrom::Start(len))?;
        Ok(Self { file, len, hash })
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)?;
        self.hash.update(bytes);
        self.len += bytes.len() as u64;
        Ok(())
    }

    fn restart(&mut self) -> io::Result<()> {
        self.file.set_len(0)?;
        self.file.rewind()?;
        self.hash = Sha256::new();
        self.len = 0;
        Ok(())
    }
}

/// The running and the finished checksum of a file. Reads off the async
/// runtime: hundreds of megabytes take a moment.
async fn hash_file(path: &Path) -> io::Result<(Sha256, [u8; 32])> {
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let mut file = File::open(path)?;
        let mut hash = Sha256::new();
        let mut buffer = vec![0; 1 << 20];
        loop {
            match file.read(&mut buffer)? {
                0 => break,
                n => hash.update(&buffer[..n]),
            }
        }
        let digest = hash.clone().finalize().into();
        Ok((hash, digest))
    })
    .await
    .map_err(io::Error::other)?
}

fn hex(digest: [u8; 32]) -> String {
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// HTTPS, or plain HTTP to this computer (a local mirror, tests).
fn allowed(url: &Url) -> bool {
    match url.scheme() {
        "https" => true,
        "http" => match url.host() {
            Some(Host::Ipv4(ip)) => ip.is_loopback(),
            Some(Host::Ipv6(ip)) => ip.is_loopback(),
            _ => false,
        },
        _ => false,
    }
}

/// First byte of the range in `Content-Range: bytes 100-199/200`.
fn range_start(response: &Response) -> Option<u64> {
    let value = response.headers().get(CONTENT_RANGE)?.to_str().ok()?;
    value
        .strip_prefix("bytes ")?
        .split('-')
        .next()?
        .parse()
        .ok()
}

fn can_retry(e: &AssetError) -> bool {
    match e {
        AssetError::Network(_) => true,
        AssetError::Status(status) => matches!(status, 408 | 429 | 500..=599),
        _ => false,
    }
}

/// Without the address: after a redirect it can contain a signed link.
fn network(e: reqwest::Error) -> AssetError {
    let e = e.without_url();
    let mut text = e.to_string();
    let mut source = std::error::Error::source(&e);
    while let Some(cause) = source {
        text = format!("{text}: {cause}");
        source = cause.source();
    }
    AssetError::Network(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_or_this_computer() {
        for (url, ok) in [
            ("https://example.org/a", true),
            ("http://127.0.0.1:8080/a", true),
            ("http://[::1]/a", true),
            ("http://example.org/a", false),
            ("http://localhost.example.org/a", false),
            ("ftp://example.org/a", false),
            ("file:///etc/passwd", false),
        ] {
            assert_eq!(allowed(&Url::parse(url).unwrap()), ok, "{url}");
        }
    }
}
