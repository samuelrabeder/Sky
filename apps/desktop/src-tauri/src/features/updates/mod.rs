//! Update status, preferences, check, install and rollback. The logic lives
//! in [`crate::updates`] and the `sky-update` crate; the updater plugin is
//! driven from Rust only.

use sky_update::channel::Channel;
use tauri::{AppHandle, State};

use super::Feature;
use crate::updates::{self, UpdateStatus, Updates};

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: None,
};

#[tauri::command]
pub fn update_status(updates: State<'_, Updates>) -> UpdateStatus {
    updates.status()
}

#[tauri::command]
pub fn update_set_prefs(
    app: AppHandle,
    updates: State<'_, Updates>,
    channel: Channel,
    auto_check: bool,
) -> Result<UpdateStatus, String> {
    updates.set_prefs(channel, auto_check)?;
    updates::ensure_auto_check(&app);
    Ok(updates.status())
}

#[tauri::command]
pub async fn update_check(
    app: AppHandle,
    updates: State<'_, Updates>,
) -> Result<UpdateStatus, String> {
    updates::check(&app, &updates).await?;
    Ok(updates.status())
}

#[tauri::command]
pub async fn update_install(
    app: AppHandle,
    updates: State<'_, Updates>,
    version: String,
) -> Result<(), String> {
    updates::install(&app, &updates, &version).await
}

#[tauri::command]
pub async fn update_rollback(app: AppHandle, updates: State<'_, Updates>) -> Result<(), String> {
    updates::rollback(&app, &updates).await
}
