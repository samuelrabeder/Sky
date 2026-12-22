use crate::sensitive::SensitiveKind;

/// Why a memory operation failed.
#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    /// Memory is switched off; nothing is read or written for the assistant.
    #[error("memory is turned off")]
    Disabled,
    /// The request leaves this computer and the user did not allow that for
    /// memories.
    #[error("memories may not be sent to services outside this computer")]
    RemoteNotAllowed,
    /// An automatic (assistant or summary) write was attempted while
    /// automatic capture is off.
    #[error("automatic memory capture is turned off")]
    AutoCaptureOff,
    /// Document indexing is switched off.
    #[error("document indexing is turned off")]
    DocumentsOff,
    /// The caller supplied a value that is not allowed.
    #[error("{0}")]
    Invalid(String),
    /// The text contains credentials or similar sensitive data and was not
    /// stored. Only the kinds are reported, never the values.
    #[error("not stored: the text contains {}", kinds_list(.0))]
    Sensitive(Vec<SensitiveKind>),
    #[error("no such memory: {0}")]
    NotFound(String),
    /// Writes are blocked for this session (database from a newer Sky).
    #[error("memory cannot be changed: {0}")]
    ReadOnly(String),
    #[error("memory database error: {0}")]
    Database(String),
    #[error("file error: {0}")]
    Io(String),
    #[error("embedding failed: {0}")]
    Embedding(String),
    /// A backup, export or import file is not usable.
    #[error("{0}")]
    Format(String),
    #[error("cancelled")]
    Cancelled,
}

fn kinds_list(kinds: &[SensitiveKind]) -> String {
    kinds
        .iter()
        .map(|k| k.name())
        .collect::<Vec<_>>()
        .join(", ")
}

impl From<rusqlite::Error> for MemoryError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(e.to_string())
    }
}

impl From<std::io::Error> for MemoryError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, MemoryError>;

impl From<rusqlite::types::FromSqlError> for MemoryError {
    fn from(e: rusqlite::types::FromSqlError) -> Self {
        Self::Database(e.to_string())
    }
}
