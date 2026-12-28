//! HTTP plumbing shared by all providers: URL validation, client setup,
//! secret handling, error classification and body reading.

use std::error::Error as _;
use std::fmt;
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use reqwest::header::{HeaderMap, HeaderValue, CONTENT_TYPE, RETRY_AFTER};
use sky_permissions::network::HostClass;
use url::{Host, Url};

use crate::limits::LimitStore;
use crate::{ProviderError, ProviderStatus};

pub(crate) const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const STATUS_TIMEOUT: Duration = Duration::from_secs(3);
pub(crate) const LIST_TIMEOUT: Duration = Duration::from_secs(15);
/// Time allowed for the first response data of a chat. Generous because a
/// local server may have to load the model into memory first.
pub const DEFAULT_FIRST_CHUNK_TIMEOUT: Duration = Duration::from_secs(300);
/// Longest silence tolerated between body chunks once a chat is streaming.
pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Longest silence tolerated between progress records of a model download.
/// Larger than the chat value: a pull may stall while the server verifies or
/// assembles large layers.
pub const DEFAULT_PULL_IDLE_TIMEOUT: Duration = Duration::from_secs(300);
/// Error bodies are only used for a short message; never read more than this.
const ERROR_BODY_LIMIT: usize = 64 * 1024;
const ERROR_BODY_TIMEOUT: Duration = Duration::from_secs(10);
const ERROR_MESSAGE_CHARS: usize = 300;
/// Responses of the small JSON endpoints (model lists) are capped at this size.
pub(crate) const JSON_BODY_LIMIT: usize = 16 * 1024 * 1024;

/// An API key. Never printed, never part of an error message.
#[derive(Clone)]
pub(crate) struct Secret(String);

impl Secret {
    /// Trims `raw` and checks it can be sent as an HTTP header value. The
    /// error text never contains the key.
    pub(crate) fn parse(raw: &str) -> Result<Self, ProviderError> {
        let key = raw.trim();
        if key.is_empty() {
            return Err(ProviderError::Config("the API key is empty".into()));
        }
        if HeaderValue::from_str(key).is_err() {
            return Err(ProviderError::Config(
                "the API key contains characters that cannot be sent in an HTTP header".into(),
            ));
        }
        Ok(Self(key.to_owned()))
    }

    /// Header value marked sensitive so HTTP stacks keep it out of logs.
    pub(crate) fn header_value(&self) -> HeaderValue {
        let mut value =
            HeaderValue::from_str(&self.0).expect("validated when the secret was created");
        value.set_sensitive(true);
        value
    }

    pub(crate) fn bearer_value(&self) -> HeaderValue {
        let mut value = HeaderValue::from_str(&format!("Bearer {}", self.0))
            .expect("validated when the secret was created");
        value.set_sensitive(true);
        value
    }

    /// Removes the key from text that came from a server.
    pub(crate) fn scrub(&self, text: &str) -> String {
        text.replace(&self.0, "[redacted]")
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// Parses and validates a provider base URL.
///
/// It must be `http` or `https` with a host, must not embed credentials, a
/// query string or a fragment, and gets a trailing slash so that relative
/// paths join underneath it. With `https_unless_loopback`, plain `http` is
/// only accepted for loopback hosts. Error messages never echo the URL, which
/// may hold secrets.
pub(crate) fn parse_base_url(
    raw: &str,
    label: &str,
    https_unless_loopback: bool,
) -> Result<Url, ProviderError> {
    let mut url = Url::parse(raw.trim())
        .map_err(|e| ProviderError::Config(format!("invalid {label} URL: {e}")))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(ProviderError::Config(format!(
            "{label} URL must use http or https, got {:?}",
            url.scheme()
        )));
    }
    if url.host().is_none() {
        return Err(ProviderError::Config(format!(
            "{label} URL must include a host"
        )));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(ProviderError::Config(format!(
            "{label} URL must not contain a username or password"
        )));
    }
    // Link-local addresses host cloud instance metadata services, which hand
    // out credentials; no model server lives there.
    if sky_permissions::network::classify_url(&url) == Some(HostClass::LinkLocal) {
        return Err(ProviderError::Config(format!(
            "{label} URL must not point at a link-local or cloud metadata address"
        )));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(ProviderError::Config(format!(
            "{label} URL must not contain a query string or fragment"
        )));
    }
    if https_unless_loopback && url.scheme() == "http" && !is_loopback(&url) {
        return Err(ProviderError::Config(format!(
            "{label} URL must use https (plain http is only allowed for localhost)"
        )));
    }
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    Ok(url)
}

/// Builds the HTTP client: short connect timeout, redirects are never
/// followed (a redirect could carry credentials elsewhere), and loopback
/// servers are contacted directly even when a system proxy is configured.
pub(crate) fn build_client(base_url: &Url) -> Result<reqwest::Client, ProviderError> {
    let mut client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(concat!("sky-providers/", env!("CARGO_PKG_VERSION")));
    if is_loopback(base_url) {
        client = client.no_proxy();
    }
    client
        .build()
        .map_err(|e| ProviderError::Config(format!("HTTP client: {e}")))
}

/// Joins a static relative API path under the base URL.
pub(crate) fn join(base: &Url, path: &str) -> Url {
    base.join(path)
        .expect("static API paths are valid relative URLs")
}

/// True when the URL points at this machine (`localhost`, 127.0.0.0/8, ::1).
pub(crate) fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(d)) => {
            let d = d.to_ascii_lowercase();
            d == "localhost"
        }
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}

/// True when `endpoint` is a plain `http://` URL whose host is not this
/// machine: messages and API keys would cross the network unencrypted.
/// Unparsable endpoints are not reported (they cannot be used anyway).
pub fn is_insecure_endpoint(endpoint: &str) -> bool {
    Url::parse(endpoint).is_ok_and(|url| url.scheme() == "http" && !is_loopback(&url))
}

/// True when `endpoint` points at this machine. Unparsable endpoints are
/// not.
pub fn is_loopback_endpoint(endpoint: &str) -> bool {
    Url::parse(endpoint).is_ok_and(|url| is_loopback(&url))
}

pub(crate) fn timeout_error(provider: &str, message: impl Into<String>) -> ProviderError {
    ProviderError::Timeout {
        provider: provider.into(),
        message: message.into(),
    }
}

pub(crate) fn invalid_response(provider: &str, message: impl Into<String>) -> ProviderError {
    ProviderError::InvalidResponse {
        provider: provider.into(),
        message: message.into(),
    }
}

pub(crate) fn describe(err: &reqwest::Error) -> String {
    if err.is_connect() {
        "connection refused or host unreachable".into()
    } else if err.is_timeout() {
        "request timed out".into()
    } else {
        // Never echo the request URL: error text reaches the UI.
        let mut text = err.to_string();
        if let Some(url) = err.url() {
            text = text.replace(url.as_str(), "<endpoint>");
        }
        let mut source = err.source();
        while let Some(cause) = source {
            text.push_str(": ");
            text.push_str(&cause.to_string());
            source = cause.source();
        }
        text
    }
}

/// Classifies a failure to obtain a response: connection problems are
/// `Unreachable`, an expired request deadline is `Timeout`.
pub(crate) fn request_error(provider: &str, endpoint: &Url, err: &reqwest::Error) -> ProviderError {
    if err.is_timeout() && !err.is_connect() {
        timeout_error(provider, describe(err))
    } else {
        ProviderError::Unreachable {
            provider: provider.into(),
            endpoint: endpoint.to_string(),
            message: describe(err),
        }
    }
}

/// Maps a failure while reading a response body.
pub(crate) fn body_error(provider: &str, err: &reqwest::Error) -> ProviderError {
    if err.is_timeout() {
        timeout_error(provider, describe(err))
    } else {
        ProviderError::Interrupted {
            provider: provider.into(),
            message: describe(err),
        }
    }
}

/// Reads at most `limit` bytes of a response body, within a fixed time budget.
pub(crate) async fn read_capped(resp: reqwest::Response, limit: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut body = resp.bytes_stream();
    let read = async {
        while let Some(Ok(chunk)) = body.next().await {
            let room = limit - out.len();
            out.extend_from_slice(&chunk[..chunk.len().min(room)]);
            if out.len() >= limit {
                break;
            }
        }
    };
    // On timeout, whatever arrived so far is still good enough for a message.
    let _ = tokio::time::timeout(ERROR_BODY_TIMEOUT, read).await;
    out
}

/// Reads and parses a JSON response body of a successful request. Bodies
/// larger than [`JSON_BODY_LIMIT`] are rejected.
pub(crate) async fn read_json<T: serde::de::DeserializeOwned>(
    provider: &str,
    what: &str,
    resp: reqwest::Response,
) -> Result<T, ProviderError> {
    read_json_limited(provider, what, resp, JSON_BODY_LIMIT).await
}

/// Like [`read_json`] with an explicit size limit.
pub(crate) async fn read_json_limited<T: serde::de::DeserializeOwned>(
    provider: &str,
    what: &str,
    resp: reqwest::Response,
    limit: usize,
) -> Result<T, ProviderError> {
    let mut out = Vec::new();
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|e| body_error(provider, &e))?;
        if out.len() + chunk.len() > limit {
            return Err(invalid_response(
                provider,
                format!("{what}: response exceeds {} MiB", limit >> 20),
            ));
        }
        out.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&out).map_err(|e| invalid_response(provider, format!("{what}: {e}")))
}

/// Serializes a request body once, so retries reuse the same bytes instead
/// of encoding (possibly megabytes of image data) again. Cloning the result
/// is cheap.
pub(crate) fn json_body<T: serde::Serialize>(body: &T) -> Result<Bytes, ProviderError> {
    serde_json::to_vec(body)
        .map(Bytes::from)
        .map_err(|e| ProviderError::InvalidRequest(format!("could not encode the request: {e}")))
}

/// Attaches a body produced by [`json_body`].
pub(crate) fn with_json(request: reqwest::RequestBuilder, body: &Bytes) -> reqwest::RequestBuilder {
    request
        .header(CONTENT_TYPE, "application/json")
        .body(body.clone())
}

/// Sends `request` and returns the response if its status is successful.
/// Waiting for the response headers is limited to `timeout`; failures are
/// mapped to [`ProviderError`]s (see [`classify`]).
pub(crate) async fn send_checked(
    ctx: ErrorContext<'_>,
    endpoint: &Url,
    request: reqwest::RequestBuilder,
    timeout: Duration,
) -> Result<reqwest::Response, ProviderError> {
    let resp = match tokio::time::timeout(timeout, request.send()).await {
        Ok(result) => result.map_err(|e| request_error(ctx.provider, endpoint, &e))?,
        Err(_) => {
            return Err(timeout_error(
                ctx.provider,
                format!("no response within {timeout:?}"),
            ))
        }
    };
    if let Some(limits) = ctx.limits {
        limits.observe(resp.headers());
    }
    if resp.status().is_success() {
        Ok(resp)
    } else {
        Err(error_from_response(&ctx, resp).await)
    }
}

/// Reachability probe: one short request whose status code decides. The
/// body is not read.
pub(crate) async fn probe(
    provider: &str,
    endpoint: &Url,
    request: reqwest::RequestBuilder,
) -> ProviderStatus {
    let reason = match tokio::time::timeout(STATUS_TIMEOUT, request.send()).await {
        Err(_) => "request timed out".to_owned(),
        Ok(Err(e)) => request_error(provider, endpoint, &e).to_string(),
        Ok(Ok(resp)) => {
            let status = resp.status().as_u16();
            match status {
                200..=299 => return ProviderStatus::Available { version: None },
                401 | 403 => format!("authentication failed (HTTP {status})"),
                300..=399 => format!("unexpected redirect (HTTP {status})"),
                _ => format!("HTTP {status}"),
            }
        }
    };
    ProviderStatus::Unavailable { reason }
}

/// Parses a `Retry-After` header given in whole seconds. HTTP dates are
/// ignored.
pub(crate) fn retry_after(headers: &HeaderMap) -> Option<Duration> {
    let secs: u64 = headers
        .get(RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim()
        .parse()
        .ok()?;
    Some(Duration::from_secs(secs))
}

/// Everything the error classifier needs to know about a request.
pub(crate) struct ErrorContext<'a> {
    pub(crate) provider: &'a str,
    /// Model of a chat request; enables [`ProviderError::ModelNotFound`].
    pub(crate) model: Option<&'a str>,
    pub(crate) secret: Option<&'a Secret>,
    /// Where rate-limit headers of the response are kept.
    pub(crate) limits: Option<&'a LimitStore>,
}

/// Wording that hosted APIs use when a prompt exceeds the context window.
const CONTEXT_LENGTH_HINTS: &[&str] = &[
    "context length",
    "context_length",
    "context window",
    "maximum context",
    "too many tokens",
    "prompt is too long",
    "token limit",
    "tokens exceed",
    "input token count",
    "maximum number of tokens",
    "reduce the length",
];

/// Extracts a human-readable message from a JSON or plain-text error body.
fn error_message(body: &str) -> String {
    let parsed = serde_json::from_str::<serde_json::Value>(body).ok();
    let from_json = parsed.as_ref().and_then(|v| {
        let error = v.get("error").unwrap_or(v);
        error
            .as_str()
            .or_else(|| error.get("message").and_then(|m| m.as_str()))
            .or_else(|| v.get("message").and_then(|m| m.as_str()))
            .map(str::to_owned)
    });
    from_json.unwrap_or_else(|| body.trim().to_owned())
}

/// Turns an unsuccessful response into the matching [`ProviderError`].
pub(crate) async fn error_from_response(
    ctx: &ErrorContext<'_>,
    resp: reqwest::Response,
) -> ProviderError {
    let status = resp.status().as_u16();
    let retry_after = retry_after(resp.headers());
    let body = read_capped(resp, ERROR_BODY_LIMIT).await;
    let body = String::from_utf8_lossy(&body);
    classify(ctx, status, &body, retry_after)
}

pub(crate) fn classify(
    ctx: &ErrorContext<'_>,
    status: u16,
    body: &str,
    retry_after: Option<Duration>,
) -> ProviderError {
    let mut message = error_message(body);
    if let Some(secret) = ctx.secret {
        message = secret.scrub(&message);
    }
    let mut message: String = message.chars().take(ERROR_MESSAGE_CHARS).collect();
    let provider = ctx.provider.to_owned();
    if (300..400).contains(&status) {
        return ProviderError::Http {
            provider,
            status,
            message: "unexpected redirect (redirects are not followed)".into(),
        };
    }
    let lower = body.to_lowercase();
    if message.is_empty() {
        message = format!("HTTP {status}");
    }
    match status {
        401 | 403 => ProviderError::Auth { provider, message },
        // Gemini reports an invalid key as a plain 400.
        400 if lower.contains("api_key_invalid") || lower.contains("api key not valid") => {
            ProviderError::Auth { provider, message }
        }
        429 => ProviderError::RateLimited {
            provider,
            message,
            retry_after,
        },
        400 | 413 if CONTEXT_LENGTH_HINTS.iter().any(|h| lower.contains(h)) => {
            ProviderError::ContextLength { provider, message }
        }
        404 if ctx.model.is_some()
            && lower.contains("model")
            && ["not found", "not_found", "does not exist"]
                .iter()
                .any(|h| lower.contains(h)) =>
        {
            ProviderError::ModelNotFound(ctx.model.unwrap_or_default().to_owned())
        }
        _ => ProviderError::Http {
            provider,
            status,
            message,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(model: Option<&str>) -> ErrorContext<'_> {
        ErrorContext {
            provider: "P",
            model,
            secret: None,
            limits: None,
        }
    }

    #[test]
    fn rejects_bad_urls() {
        assert!(parse_base_url("not a url", "X", false).is_err());
        assert!(parse_base_url("ftp://localhost", "X", false).is_err());
        assert!(parse_base_url("file:///etc/passwd", "X", false).is_err());
    }

    #[test]
    fn rejects_link_local_and_metadata_addresses() {
        for url in [
            "http://169.254.169.254/v1",
            "https://169.254.169.254",
            "http://[fe80::1]:11434",
            "http://metadata.google.internal/",
        ] {
            let err = parse_base_url(url, "Test", false).unwrap_err().to_string();
            assert!(err.contains("link-local"), "{url}: {err}");
        }
        assert!(parse_base_url("http://192.168.1.5:11434", "Test", false).is_ok());
    }

    #[test]
    fn rejects_credentials_query_and_fragment_without_echoing_them() {
        for url in [
            "http://user:s3cret@localhost:1",
            "http://:s3cret@localhost:1",
            "https://example.com/v1?key=s3cret",
            "https://example.com/v1#s3cret",
        ] {
            let err = parse_base_url(url, "X", false).unwrap_err();
            assert_eq!(err.code(), "config", "{url}");
            assert!(!err.to_string().contains("s3cret"), "{url}");
        }
    }

    #[test]
    fn https_rule_exempts_loopback_only() {
        assert!(parse_base_url("http://example.com/v1", "X", true).is_err());
        assert!(parse_base_url("http://192.168.1.2/v1", "X", true).is_err());
        assert!(parse_base_url("https://example.com/v1", "X", true).is_ok());
        assert!(parse_base_url("http://localhost:8080/v1", "X", true).is_ok());
        assert!(parse_base_url("http://127.0.0.1:8080/v1", "X", true).is_ok());
        assert!(parse_base_url("http://[::1]:8080/v1", "X", true).is_ok());
        assert!(parse_base_url("http://example.com/v1", "X", false).is_ok());
    }

    #[test]
    fn adds_a_trailing_slash_and_joins_below_the_prefix() {
        let url = parse_base_url("http://host:1/proxy/v1", "X", false).unwrap();
        assert_eq!(url.as_str(), "http://host:1/proxy/v1/");
        assert_eq!(
            join(&url, "models").as_str(),
            "http://host:1/proxy/v1/models"
        );
    }

    #[test]
    fn insecure_endpoints_are_plain_http_to_other_hosts() {
        assert!(is_insecure_endpoint("http://192.168.1.10:11434/"));
        assert!(is_insecure_endpoint("http://example.com/v1/"));
        assert!(!is_insecure_endpoint("https://example.com/v1/"));
        assert!(!is_insecure_endpoint("http://localhost:11434/"));
        assert!(!is_insecure_endpoint("http://127.0.0.1:11434/"));
        assert!(!is_insecure_endpoint("http://[::1]:11434/"));
        assert!(!is_insecure_endpoint("not a url"));
    }

    #[test]
    fn detects_loopback_hosts() {
        let loopback = |s: &str| is_loopback(&Url::parse(s).unwrap());
        assert!(loopback("http://localhost:11434"));
        assert!(loopback("http://LOCALHOST:11434"));
        assert!(loopback("http://127.0.0.1:11434"));
        assert!(loopback("http://127.1.2.3:11434"));
        assert!(loopback("http://[::1]:11434"));
        assert!(!loopback("http://192.168.1.10:11434"));
        assert!(!loopback("http://example.com"));
        assert!(!loopback("http://localhost.example.com"));
        assert!(!loopback("http://[2001:db8::1]:11434"));
    }

    #[test]
    fn secret_never_shows_in_debug_or_errors() {
        let secret = Secret::parse("  sk-very-secret \n").unwrap();
        assert!(!format!("{secret:?}").contains("very-secret"));
        assert!(secret.header_value().is_sensitive());
        assert!(secret.bearer_value().is_sensitive());
        for bad in ["", "   ", "line\nbreak", "uml\u{e4}ut"] {
            let err = Secret::parse(bad).unwrap_err();
            assert_eq!(err.code(), "config");
            assert!(!err.to_string().contains("break"));
        }
    }

    #[test]
    fn classifies_statuses() {
        let c = ctx(Some("m"));
        let body = r#"{"error":{"message":"nope"}}"#;
        assert_eq!(classify(&c, 401, body, None).code(), "auth");
        assert_eq!(classify(&c, 403, body, None).code(), "auth");
        assert_eq!(classify(&c, 500, body, None).code(), "http");
        assert_eq!(classify(&c, 400, body, None).code(), "http");
        let limited = classify(&c, 429, body, Some(Duration::from_secs(2)));
        assert_eq!(limited.code(), "rateLimited");
        assert_eq!(limited.retry_after(), Some(Duration::from_secs(2)));
        assert_eq!(classify(&c, 307, "", None).code(), "http");
    }

    #[test]
    fn detects_context_length_wording() {
        let c = ctx(Some("m"));
        for body in [
            r#"{"error":{"message":"This model's maximum context length is 8192 tokens","code":"context_length_exceeded"}}"#,
            r#"{"type":"error","error":{"type":"invalid_request_error","message":"prompt is too long: 250000 tokens > 200000 maximum"}}"#,
            r#"{"error":{"code":400,"message":"The input token count (3000000) exceeds the maximum number of tokens allowed (1048576).","status":"INVALID_ARGUMENT"}}"#,
        ] {
            assert_eq!(
                classify(&c, 400, body, None).code(),
                "contextLength",
                "{body}"
            );
        }
        assert_eq!(
            classify(&c, 413, "too many tokens", None).code(),
            "contextLength"
        );
        // The wording only counts for 400 and 413.
        assert_eq!(classify(&c, 500, "context length", None).code(), "http");
    }

    #[test]
    fn gemini_invalid_key_is_an_auth_error() {
        let body = r#"{"error":{"code":400,"message":"API key not valid. Please pass a valid API key.","status":"INVALID_ARGUMENT"}}"#;
        assert_eq!(classify(&ctx(None), 400, body, None).code(), "auth");
    }

    #[test]
    fn model_not_found_needs_a_model_and_matching_wording() {
        let body = r#"{"error":{"message":"The model `x` does not exist"}}"#;
        assert_eq!(
            classify(&ctx(Some("x")), 404, body, None).code(),
            "modelNotFound"
        );
        assert_eq!(classify(&ctx(None), 404, body, None).code(), "http");
        assert_eq!(
            classify(&ctx(Some("x")), 404, r#"{"error":"no such route"}"#, None).code(),
            "http"
        );
    }

    #[test]
    fn messages_are_truncated_and_scrubbed() {
        let secret = Secret::parse("sk-abc123").unwrap();
        let c = ErrorContext {
            provider: "P",
            model: None,
            secret: Some(&secret),
            limits: None,
        };
        let body = format!(
            r#"{{"error":{{"message":"bad key sk-abc123 {}"}}}}"#,
            "x".repeat(1000)
        );
        let err = classify(&c, 401, &body, None);
        let text = err.to_string();
        assert!(!text.contains("sk-abc123"), "{text}");
        assert!(text.contains("[redacted]"));
        assert!(text.chars().count() < 400);
    }

    #[test]
    fn parses_retry_after_seconds_only() {
        let mut h = HeaderMap::new();
        h.insert(RETRY_AFTER, HeaderValue::from_static("7"));
        assert_eq!(retry_after(&h), Some(Duration::from_secs(7)));
        h.insert(
            RETRY_AFTER,
            HeaderValue::from_static("Wed, 21 Oct 2026 07:28:00 GMT"),
        );
        assert_eq!(retry_after(&h), None);
        assert_eq!(retry_after(&HeaderMap::new()), None);
    }
}
