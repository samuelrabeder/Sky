//! Memory: what the user asked Sky to remember (chapter 08). The logic
//! lives in [`crate::memory`]; adding memories to a chat request is part of
//! the `chat` command.

use std::error::Error;

use sky_memory::{MemoryKind, Resolution};
use tauri::{AppHandle, Manager};

use super::{blocking, Feature};
use crate::error::AppError;
use crate::files;
use crate::memory::{
    ConflictEntry, DeleteAllReport, Entry, EntryPatch, MemoryState, Overview, SaveResult,
};
use crate::state::AppState;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: Some(setup),
};

const EXPORT_FILE_NAME: &str = "sky-memory.json";

fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let data_dir = app.state::<AppState>().data_dir.clone();
    app.manage(MemoryState::new(data_dir.as_deref()));
    Ok(())
}

/// Runs `f` with the memory state off the async runtime (SQLite blocks).
async fn with_memory<T: Send + 'static>(
    app: &AppHandle,
    f: impl FnOnce(&MemoryState) -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    let handle = app.clone();
    blocking(app, move |_| f(&handle.state::<MemoryState>())).await
}

#[tauri::command]
pub async fn memory_overview(app: AppHandle) -> Result<Overview, AppError> {
    with_memory(&app, MemoryState::overview).await
}

/// Turns memory on or off, and allows or forbids memories in requests that
/// leave this computer. Absent values stay as they are.
#[tauri::command]
pub async fn memory_configure(
    app: AppHandle,
    enabled: Option<bool>,
    allow_remote: Option<bool>,
) -> Result<Overview, AppError> {
    with_memory(&app, move |m| m.configure(enabled, allow_remote)).await
}

/// Memories, newest first; with a `query` the best matches instead (then
/// `offset` is ignored). At most 100 per call.
#[tauri::command]
pub async fn memory_list(
    app: AppHandle,
    query: String,
    offset: usize,
    limit: usize,
) -> Result<Vec<Entry>, AppError> {
    with_memory(&app, move |m| m.list(&query, offset, limit)).await
}

#[tauri::command]
pub async fn memory_add(
    app: AppHandle,
    kind: MemoryKind,
    content: String,
    confirm_sensitive: bool,
) -> Result<SaveResult, AppError> {
    with_memory(&app, move |m| m.add(kind, content, confirm_sensitive)).await
}

#[tauri::command]
pub async fn memory_update(
    app: AppHandle,
    id: String,
    patch: EntryPatch,
) -> Result<SaveResult, AppError> {
    with_memory(&app, move |m| m.update(&id, patch)).await
}

#[tauri::command]
pub async fn memory_delete(app: AppHandle, id: String) -> Result<(), AppError> {
    with_memory(&app, move |m| m.delete(&id)).await
}

#[tauri::command]
pub async fn memory_conflicts(app: AppHandle) -> Result<Vec<ConflictEntry>, AppError> {
    with_memory(&app, MemoryState::conflicts).await
}

#[tauri::command]
pub async fn memory_resolve_conflict(
    app: AppHandle,
    id: i64,
    resolution: Resolution,
) -> Result<(), AppError> {
    with_memory(&app, move |m| m.resolve_conflict(id, resolution)).await
}

/// Deletes every memory and every copy of them Sky keeps.
#[tauri::command]
pub async fn memory_delete_all(app: AppHandle) -> Result<DeleteAllReport, AppError> {
    with_memory(&app, MemoryState::delete_all).await
}

/// Saves the memories as JSON through the native save dialog. Returns the
/// saved path, or `None` if the user cancelled.
#[tauri::command]
pub async fn memory_export(app: AppHandle) -> Result<Option<String>, AppError> {
    let ticket = files::take_save_dialog()?;
    let content = with_memory(&app, MemoryState::export).await?;
    files::save_with_ticket(&app, ticket, EXPORT_FILE_NAME, content).await
}
