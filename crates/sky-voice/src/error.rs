//! Error type shared by every voice module.

use thiserror::Error;

/// Errors produced by the voice engine.
#[derive(Debug, Error)]
pub enum VoiceError {
    /// Audio device or stream problem (no device, device lost, format).
    #[error("audio: {0}")]
    Audio(String),
    /// A model file is missing, corrupt or has a wrong checksum.
    #[error("model: {0}")]
    Model(String),
    /// A backend (speech recognizer, synthesizer, phonemizer) failed.
    #[error("backend: {0}")]
    Backend(String),
    /// Invalid configuration value.
    #[error("config: {0}")]
    Config(String),
    /// The requested feature is not available in this build or on this system.
    #[error("unsupported: {0}")]
    Unsupported(String),
    /// The operation was cancelled by the caller.
    #[error("cancelled")]
    Cancelled,
    /// The host does not allow the microphone now; the message is for the user.
    #[error("not allowed: {0}")]
    NotAllowed(String),
    /// File system error.
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
}

/// Result alias for the voice engine.
pub type Result<T> = std::result::Result<T, VoiceError>;
