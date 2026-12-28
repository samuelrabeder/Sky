//! Errors of IPC commands that are not about a provider (settings, files,
//! stored conversations, request bookkeeping).
//!
//! On the wire an [`AppError`] looks exactly like a
//! [`ProviderError`](sky_providers::ProviderError): `{ code, message }` with
//! a stable, camelCase `code`. The codes below existed before as
//! `ProviderError` variants; their code and message text are unchanged, so
//! the frontend (`apps/desktop/src/lib/appError.ts`) handles both the same
//! way. A provider failure inside a non-provider command is passed through
//! unchanged as [`AppError::Provider`].
//!
//! New codes go here (and into `appError.ts`, which a test keeps in sync),
//! not into `ProviderError`.

use serde::ser::SerializeStruct;
use serde::{Serialize, Serializer};
use sky_providers::ProviderError;

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    /// The caller's request is malformed or not allowed right now; retrying
    /// it unchanged cannot help.
    #[error("invalid request: {0}")]
    InvalidRequest(String),
    /// A setting value is not acceptable (for example a malformed hotkey).
    #[error("invalid setting: {0}")]
    InvalidSetting(String),
    /// A valid setting could not be saved or applied; nothing changed.
    #[error("could not change the setting: {0}")]
    SettingFailed(String),
    /// A local file could not be read or written.
    #[error("file error: {0}")]
    Io(String),
    /// The named item (for example a stored conversation) does not exist.
    #[error("{0}")]
    NotFound(String),
    /// The database cannot be written this session (for example a file
    /// from a newer Sky); the message names why. Reads still work.
    #[error("{0}")]
    StoreReadOnly(String),
    /// A connected tool server did not start or stopped; the message is its
    /// own or the system's.
    #[error("{0}")]
    ServerFailed(String),
    /// A provider error, serialised as the provider error itself.
    #[error(transparent)]
    Provider(#[from] ProviderError),
}

impl AppError {
    /// Every code an `AppError` of its own (not [`AppError::Provider`]) can
    /// carry. Mirrored by `APP_ERROR_CODES` in `appError.ts`; the tests
    /// check both lists.
    #[cfg(test)]
    pub const CODES: &'static [&'static str] = &[
        "invalidRequest",
        "invalidSetting",
        "settingFailed",
        "ioError",
        "notFound",
        "storeReadOnly",
        "serverFailed",
    ];

    /// Stable machine-readable code for the UI.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRequest(_) => "invalidRequest",
            Self::InvalidSetting(_) => "invalidSetting",
            Self::SettingFailed(_) => "settingFailed",
            Self::Io(_) => "ioError",
            Self::NotFound(_) => "notFound",
            Self::StoreReadOnly(_) => "storeReadOnly",
            Self::ServerFailed(_) => "serverFailed",
            Self::Provider(e) => e.code(),
        }
    }
}

impl Serialize for AppError {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Self::Provider(e) = self {
            return e.serialize(serializer);
        }
        let mut s = serializer.serialize_struct("AppError", 2)?;
        s.serialize_field("code", self.code())?;
        s.serialize_field("message", &self.to_string())?;
        s.end()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn json<T: Serialize>(value: T) -> serde_json::Value {
        serde_json::to_value(value).unwrap()
    }

    /// The codes moved from `ProviderError` keep their exact wire format.
    #[test]
    fn wire_format_matches_the_former_provider_errors() {
        let pairs = [
            (
                AppError::InvalidRequest("x y".into()),
                ProviderError::InvalidRequest("x y".into()),
            ),
            (
                AppError::InvalidSetting("hotkey: bad".into()),
                ProviderError::InvalidSetting("hotkey: bad".into()),
            ),
            (
                AppError::SettingFailed("autostart: no".into()),
                ProviderError::SettingFailed("autostart: no".into()),
            ),
            (
                AppError::Io("disk full".into()),
                ProviderError::Io("disk full".into()),
            ),
        ];
        for (app, provider) in pairs {
            assert_eq!(app.code(), provider.code());
            assert_eq!(json(&app), json(&provider));
        }
    }

    #[test]
    fn serialises_code_and_message() {
        assert_eq!(
            json(AppError::Io("disk full".into())),
            serde_json::json!({ "code": "ioError", "message": "file error: disk full" })
        );
    }

    #[test]
    fn store_codes_carry_the_plain_message() {
        assert_eq!(
            json(AppError::NotFound("the conversation does not exist".into())),
            serde_json::json!({ "code": "notFound", "message": "the conversation does not exist" })
        );
        assert_eq!(
            json(AppError::StoreReadOnly("written by a newer Sky".into())),
            serde_json::json!({ "code": "storeReadOnly", "message": "written by a newer Sky" })
        );
    }

    #[test]
    fn provider_errors_pass_through_unchanged() {
        let provider = || ProviderError::RateLimited {
            provider: "p".into(),
            message: "slow down".into(),
            retry_after: Some(std::time::Duration::from_millis(1500)),
        };
        let app = AppError::from(provider());
        assert_eq!(app.code(), "rateLimited");
        assert_eq!(app.to_string(), provider().to_string());
        assert_eq!(json(&app), json(provider()));
    }

    #[test]
    fn codes_list_is_complete_and_unique() {
        let own = [
            AppError::InvalidRequest(String::new()),
            AppError::InvalidSetting(String::new()),
            AppError::SettingFailed(String::new()),
            AppError::Io(String::new()),
            AppError::NotFound(String::new()),
            AppError::StoreReadOnly(String::new()),
            AppError::ServerFailed(String::new()),
        ];
        let codes: Vec<_> = own.iter().map(AppError::code).collect();
        assert_eq!(codes, AppError::CODES);
        let mut unique = codes.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), codes.len());
    }

    /// `appError.ts` lists the same codes in the same order.
    #[test]
    fn typescript_mirror_lists_the_same_codes() {
        let ts = include_str!("../../src/lib/appError.ts");
        let list = ts
            .split("APP_ERROR_CODES = [")
            .nth(1)
            .and_then(|r| r.split(']').next())
            .expect("APP_ERROR_CODES in appError.ts");
        // Line comments inside the list are ignored.
        let without_comments: String = list
            .lines()
            .map(|line| line.split("//").next().unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n");
        let codes: Vec<_> = without_comments
            .split(',')
            .map(|c| c.trim().trim_matches('"'))
            .filter(|c| !c.is_empty())
            .collect();
        assert_eq!(codes, AppError::CODES);
    }
}
