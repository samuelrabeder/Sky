//! Error type shared by the engine and the backends.

use serde::{Deserialize, Serialize};

use crate::action::{Capability, Mode};

/// Which limit stopped a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LimitKind {
    Steps,
    RunTime,
    StepTime,
    RepeatedAction,
    TextLength,
    CaptureSize,
    TreeSize,
}

/// Why an automation step failed. Every variant is safe to show to the user;
/// none carries screen or clipboard content.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "camelCase", tag = "code", content = "detail")]
pub enum AutomationError {
    /// The emergency stop or the run's abort signal fired.
    #[error("stopped: {0}")]
    Cancelled(String),
    /// The permission gate refused the step.
    #[error("not permitted: {0}")]
    Denied(String),
    /// The configured mode does not allow this kind of action.
    #[error("{action} needs {required:?} mode, the run is in {current:?} mode")]
    ModeForbids {
        action: String,
        required: Mode,
        current: Mode,
    },
    /// An operating-system permission (for example macOS Accessibility or
    /// Screen Recording) is missing. Sky never tries to work around it.
    #[error("missing operating-system permission: {0}")]
    MissingOsPermission(String),
    /// Automation needs a working emergency stop and none is armed.
    #[error("the emergency stop is not armed; automation refuses to start")]
    NotArmed,
    #[error("another automation run is active")]
    Busy,
    #[error("{kind:?} limit reached: {detail}")]
    Limit { kind: LimitKind, detail: String },
    #[error("timed out: {0}")]
    Timeout(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("{what} is ambiguous: {count} matches")]
    Ambiguous { what: String, count: usize },
    /// The foreground window changed between planning and acting.
    #[error("focus changed: expected {expected}, found {actual}")]
    FocusMismatch { expected: String, actual: String },
    /// The target is no longer what the user was shown when they approved.
    #[error("the target changed after it was approved: {0}")]
    TargetChanged(String),
    /// The user moved the pointer while Sky was acting.
    #[error("user activity detected; automation stopped")]
    UserInterference,
    /// The target is a password or other protected field.
    #[error("refused: the target is a protected field")]
    SecureField,
    /// The target belongs to Sky itself.
    #[error("refused: the target is a Sky window")]
    SelfTarget,
    #[error("invalid action: {0}")]
    Invalid(String),
    /// The backend cannot do this on this platform or session type.
    #[error("not supported here: {feature} ({reason})")]
    Unsupported { feature: String, reason: String },
    #[error("no backend for {0:?}")]
    NoBackend(Capability),
    /// The action ran but its expected effect was not observed.
    #[error("verification failed: {0}")]
    VerificationFailed(String),
    /// An operating-system call failed.
    #[error("{0}")]
    Backend(String),
}

impl AutomationError {
    pub fn unsupported(feature: impl Into<String>, reason: impl Into<String>) -> Self {
        Self::Unsupported {
            feature: feature.into(),
            reason: reason.into(),
        }
    }

    pub fn backend(e: impl std::fmt::Display) -> Self {
        Self::Backend(e.to_string())
    }

    /// Stable machine-readable code (matches the serde tag).
    pub fn code(&self) -> &'static str {
        match self {
            Self::Cancelled(_) => "cancelled",
            Self::Denied(_) => "denied",
            Self::ModeForbids { .. } => "modeForbids",
            Self::MissingOsPermission(_) => "missingOsPermission",
            Self::NotArmed => "notArmed",
            Self::Busy => "busy",
            Self::Limit { .. } => "limit",
            Self::Timeout(_) => "timeout",
            Self::NotFound(_) => "notFound",
            Self::Ambiguous { .. } => "ambiguous",
            Self::FocusMismatch { .. } => "focusMismatch",
            Self::TargetChanged(_) => "targetChanged",
            Self::UserInterference => "userInterference",
            Self::SecureField => "secureField",
            Self::SelfTarget => "selfTarget",
            Self::Invalid(_) => "invalid",
            Self::Unsupported { .. } => "unsupported",
            Self::NoBackend(_) => "noBackend",
            Self::VerificationFailed(_) => "verificationFailed",
            Self::Backend(_) => "backend",
        }
    }

    /// Errors that stop the whole run rather than one step.
    pub fn is_fatal(&self) -> bool {
        matches!(
            self,
            Self::Cancelled(_) | Self::NotArmed | Self::UserInterference | Self::Limit { .. }
        )
    }
}

pub type Result<T, E = AutomationError> = std::result::Result<T, E>;
