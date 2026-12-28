use std::time::Duration;

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};

#[derive(Debug, thiserror::Error)]
pub enum ProviderError {
    #[error("cannot reach {provider} at {endpoint}: {message}")]
    Unreachable {
        provider: String,
        endpoint: String,
        message: String,
    },
    #[error("{provider} returned HTTP {status}: {message}")]
    Http {
        provider: String,
        status: u16,
        message: String,
    },
    #[error("model not found: {0}")]
    ModelNotFound(String),
    #[error("invalid response from {provider}: {message}")]
    InvalidResponse { provider: String, message: String },
    #[error("{provider} reported an error: {message}")]
    Upstream { provider: String, message: String },
    /// The provider stopped answering within the allowed time.
    #[error("{provider} timed out: {message}")]
    Timeout { provider: String, message: String },
    /// The connection broke while a response was being received.
    #[error("connection to {provider} was interrupted: {message}")]
    Interrupted { provider: String, message: String },
    /// The caller's request is malformed; retrying it unchanged cannot help.
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    #[error("invalid configuration: {0}")]
    Config(String),
    #[error("unknown provider: {0}")]
    UnknownProvider(String),
    /// The API key is missing, wrong or not allowed to do this (HTTP 401/403).
    #[error("{provider} rejected the credentials: {message}")]
    Auth { provider: String, message: String },
    /// Too many requests (HTTP 429). `retry_after` is the server's hint.
    #[error("{provider} rate limit reached: {message}")]
    RateLimited {
        provider: String,
        message: String,
        retry_after: Option<Duration>,
    },
    /// The user's own monthly limit for this provider is used up.
    #[error("the monthly limit of {tokens} tokens you set for {provider} is reached")]
    MonthlyLimit { provider: String, tokens: u64 },
    /// The prompt does not fit into the model's context window.
    #[error("{provider} says the prompt is too long: {message}")]
    ContextLength { provider: String, message: String },
    /// A setting value is not acceptable (for example a malformed hotkey).
    #[error("invalid setting: {0}")]
    InvalidSetting(String),
    /// A valid setting could not be saved or applied; nothing changed.
    #[error("could not change the setting: {0}")]
    SettingFailed(String),
    /// The provider does not offer the requested operation.
    #[error("not supported: {0}")]
    Unsupported(String),
    /// A local file could not be written (for example when saving a code
    /// block).
    #[error("file error: {0}")]
    Io(String),
}

impl ProviderError {
    /// Stable machine-readable code for the UI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Unreachable { .. } => "unreachable",
            Self::Http { .. } => "http",
            Self::ModelNotFound(_) => "modelNotFound",
            Self::InvalidResponse { .. } => "invalidResponse",
            Self::Upstream { .. } => "upstream",
            Self::Timeout { .. } => "timeout",
            Self::Interrupted { .. } => "interrupted",
            Self::InvalidRequest(_) => "invalidRequest",
            Self::Config(_) => "config",
            Self::UnknownProvider(_) => "unknownProvider",
            Self::Auth { .. } => "auth",
            Self::RateLimited { .. } => "rateLimited",
            Self::MonthlyLimit { .. } => "monthlyLimit",
            Self::ContextLength { .. } => "contextLength",
            Self::InvalidSetting(_) => "invalidSetting",
            Self::SettingFailed(_) => "settingFailed",
            Self::Unsupported(_) => "unsupported",
            Self::Io(_) => "ioError",
        }
    }

    /// Whether repeating the same request may succeed: transient network
    /// failures, timeouts, rate limits and HTTP 5xx.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Unreachable { .. }
            | Self::Timeout { .. }
            | Self::Interrupted { .. }
            | Self::RateLimited { .. } => true,
            Self::Http { status, .. } => *status == 429 || (500..600).contains(status),
            Self::ModelNotFound(_)
            | Self::InvalidResponse { .. }
            | Self::Upstream { .. }
            | Self::InvalidRequest(_)
            | Self::Config(_)
            | Self::UnknownProvider(_)
            | Self::Auth { .. }
            | Self::MonthlyLimit { .. }
            | Self::ContextLength { .. }
            | Self::InvalidSetting(_)
            | Self::SettingFailed(_)
            | Self::Unsupported(_)
            | Self::Io(_) => false,
        }
    }

    /// The server's suggested wait before retrying, if it gave one.
    pub fn retry_after(&self) -> Option<Duration> {
        match self {
            Self::RateLimited { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}

impl Serialize for ProviderError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let retry_after_ms = self
            .retry_after()
            .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        let mut s = serializer
            .serialize_struct("ProviderError", 2 + usize::from(retry_after_ms.is_some()))?;
        s.serialize_field("code", self.code())?;
        s.serialize_field("message", &self.to_string())?;
        if let Some(ms) = retry_after_ms {
            s.serialize_field("retryAfterMs", &ms)?;
        }
        s.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn http(status: u16) -> ProviderError {
        ProviderError::Http {
            provider: "p".into(),
            status,
            message: String::new(),
        }
    }

    #[test]
    fn codes_are_stable() {
        let timeout = ProviderError::Timeout {
            provider: "p".into(),
            message: "m".into(),
        };
        let interrupted = ProviderError::Interrupted {
            provider: "p".into(),
            message: "m".into(),
        };
        assert_eq!(timeout.code(), "timeout");
        assert_eq!(interrupted.code(), "interrupted");
        assert_eq!(
            ProviderError::InvalidRequest("x".into()).code(),
            "invalidRequest"
        );
    }

    #[test]
    fn retryable_classification() {
        assert!(http(500).is_retryable());
        assert!(http(503).is_retryable());
        assert!(http(429).is_retryable());
        assert!(!http(400).is_retryable());
        assert!(!http(404).is_retryable());
        assert!(!http(307).is_retryable());
        assert!(ProviderError::Timeout {
            provider: "p".into(),
            message: String::new()
        }
        .is_retryable());
        assert!(ProviderError::Interrupted {
            provider: "p".into(),
            message: String::new()
        }
        .is_retryable());
        assert!(ProviderError::Unreachable {
            provider: "p".into(),
            endpoint: "e".into(),
            message: String::new()
        }
        .is_retryable());
        assert!(!ProviderError::ModelNotFound("m".into()).is_retryable());
        assert!(!ProviderError::InvalidRequest("x".into()).is_retryable());
        assert!(!ProviderError::Config("x".into()).is_retryable());
    }

    #[test]
    fn new_variants_have_codes_and_retry_rules() {
        let auth = ProviderError::Auth {
            provider: "p".into(),
            message: "bad key".into(),
        };
        let limited = ProviderError::RateLimited {
            provider: "p".into(),
            message: "slow down".into(),
            retry_after: Some(Duration::from_secs(3)),
        };
        let context = ProviderError::ContextLength {
            provider: "p".into(),
            message: "too long".into(),
        };
        assert_eq!(auth.code(), "auth");
        assert_eq!(limited.code(), "rateLimited");
        assert_eq!(context.code(), "contextLength");
        assert!(!auth.is_retryable());
        assert!(limited.is_retryable());
        assert!(!context.is_retryable());
        assert_eq!(limited.retry_after(), Some(Duration::from_secs(3)));
        assert_eq!(auth.retry_after(), None);
    }

    #[test]
    fn rate_limit_serializes_retry_after_ms_only_when_present() {
        let with = serde_json::to_value(ProviderError::RateLimited {
            provider: "p".into(),
            message: "m".into(),
            retry_after: Some(Duration::from_millis(1500)),
        })
        .unwrap();
        assert_eq!(with["code"], "rateLimited");
        assert_eq!(with["retryAfterMs"], 1500);
        let without = serde_json::to_value(ProviderError::RateLimited {
            provider: "p".into(),
            message: "m".into(),
            retry_after: None,
        })
        .unwrap();
        assert!(without.get("retryAfterMs").is_none());
    }

    #[test]
    fn settings_and_management_errors_have_codes() {
        for (err, code) in [
            (ProviderError::InvalidSetting("x".into()), "invalidSetting"),
            (ProviderError::SettingFailed("x".into()), "settingFailed"),
            (ProviderError::Unsupported("x".into()), "unsupported"),
            (ProviderError::Io("x".into()), "ioError"),
        ] {
            assert_eq!(err.code(), code);
            assert!(!err.is_retryable());
            assert_eq!(serde_json::to_value(&err).unwrap()["code"], code);
        }
    }

    #[test]
    fn serializes_code_and_message() {
        let json = serde_json::to_value(ProviderError::InvalidRequest("bad".into())).unwrap();
        assert_eq!(json["code"], "invalidRequest");
        assert_eq!(json["message"], "invalid request: bad");
    }
}
