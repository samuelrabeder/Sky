use std::fmt;
use std::time::Duration;

use serde::{Serialize, Serializer};

/// Category of an integration failure. The UI maps each kind to a message
/// and an action (for example "Grant access" or "Sign in again").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    /// A permission is missing, was revoked, or the approver declined.
    PermissionDenied,
    /// The integration is installed but disabled.
    NotEnabled,
    /// Unknown integration, tool or remote resource.
    NotFound,
    /// Arguments failed validation.
    InvalidInput,
    /// Credentials are missing, invalid or expired.
    Unauthorized,
    /// The remote service or local process could not be reached.
    NotConnected,
    /// The remote service throttled the request.
    RateLimited,
    /// The call exceeded its time limit.
    Timeout,
    /// The call was cancelled by the user, a revocation or the host.
    Cancelled,
    /// Temporary failure on the remote side, or the host is busy.
    Unavailable,
    /// The remote side violated its protocol.
    Protocol,
    /// A bug or unexpected condition inside the integration or host.
    Internal,
}

/// Error returned by integrations and by the host.
///
/// Messages are shown to the user and written to the activity log, so they
/// must never contain credentials. The host additionally scrubs every secret
/// that was handed to the integration during the call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IntegrationError {
    pub kind: ErrorKind,
    pub message: String,
    pub retryable: bool,
    #[serde(serialize_with = "ser_duration_ms", rename = "retryAfterMs")]
    pub retry_after: Option<Duration>,
}

fn ser_duration_ms<S: Serializer>(d: &Option<Duration>, s: S) -> Result<S::Ok, S::Error> {
    match d {
        Some(d) => s.serialize_some(&(d.as_millis().min(u128::from(u64::MAX)) as u64)),
        None => s.serialize_none(),
    }
}

impl IntegrationError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        let retryable = matches!(
            kind,
            ErrorKind::NotConnected
                | ErrorKind::RateLimited
                | ErrorKind::Timeout
                | ErrorKind::Unavailable
        );
        Self {
            kind,
            message: message.into(),
            retryable,
            retry_after: None,
        }
    }

    pub fn with_retry_after(mut self, after: Duration) -> Self {
        self.retry_after = Some(after);
        self
    }

    pub fn with_retryable(mut self, retryable: bool) -> Self {
        self.retryable = retryable;
        self
    }

    pub fn permission_denied(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::PermissionDenied, message)
    }
    pub fn not_found(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::NotFound, message)
    }
    pub fn invalid_input(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::InvalidInput, message)
    }
    pub fn unauthorized(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unauthorized, message)
    }
    pub fn not_connected(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::NotConnected, message)
    }
    pub fn unavailable(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Unavailable, message)
    }
    pub fn protocol(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Protocol, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Internal, message)
    }
    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "the call was cancelled")
    }
    pub fn timeout(after: Duration) -> Self {
        Self::new(
            ErrorKind::Timeout,
            format!("no result within {} ms", after.as_millis()),
        )
    }
}

impl fmt::Display for IntegrationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

impl std::error::Error for IntegrationError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retryable_defaults_and_serialization() {
        assert!(IntegrationError::unavailable("x").retryable);
        assert!(!IntegrationError::invalid_input("x").retryable);
        let e = IntegrationError::new(ErrorKind::RateLimited, "slow down")
            .with_retry_after(Duration::from_secs(3));
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["kind"], "rateLimited");
        assert_eq!(v["retryAfterMs"], 3000);
        assert_eq!(v["retryable"], true);
    }
}
