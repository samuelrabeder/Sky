//! Saving text through the native save dialog. The logic, including the
//! one-dialog-at-a-time guard, lives in [`crate::files`].

use tauri::AppHandle;

use super::Feature;
use crate::error::AppError;
use crate::files;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: None,
};

/// Lets the user save text (for example a code block) through the native save
/// dialog. `suggested_name` is reduced to a safe file name; `content` is at
/// most 10 MiB. Returns the saved path, or `None` if the user cancelled.
#[tauri::command]
pub async fn save_text_file(
    app: AppHandle,
    suggested_name: String,
    content: String,
) -> Result<Option<String>, AppError> {
    files::save_text_file(&app, &suggested_name, content).await
}
