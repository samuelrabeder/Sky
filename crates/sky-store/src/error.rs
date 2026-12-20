/// Why a settings operation failed. The shell maps the variants to the
/// `invalidSetting` and `settingFailed` IPC error codes.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// The caller supplied a value that is not allowed.
    #[error("{0}")]
    Invalid(String),
    /// Writes are blocked for this session; the reason names the cause.
    #[error("settings cannot be changed: {0}")]
    ReadOnly(String),
    #[error("settings database error: {0}")]
    Database(String),
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Database(e.to_string())
    }
}
