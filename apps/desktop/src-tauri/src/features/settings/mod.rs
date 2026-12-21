//! App settings (theme, hotkey, autostart, always on top, chat defaults).
//! The logic lives in [`crate::settings`].

use std::error::Error;

use sky_store::{AppSettings, SettingsPatch};
use tauri::{AppHandle, Manager};

use super::{blocking, Feature};
use crate::error::AppError;
use crate::resources::ResourcesState;
use crate::settings;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: Some(setup),
};

/// Brings the running app in line with the stored settings (shortcut,
/// always on top, autostart). Problems become warnings, never a failed start.
fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    settings::apply_at_startup(app);
    Ok(())
}

/// Reads the database off the async runtime, like the other settings calls.
#[tauri::command]
pub async fn get_settings(app: AppHandle) -> Result<AppSettings, AppError> {
    blocking(&app, |state| {
        state.store.settings().map_err(settings::store_error)
    })
    .await
}

#[tauri::command]
pub async fn update_settings(app: AppHandle, patch: SettingsPatch) -> Result<AppSettings, AppError> {
    let handle = app.clone();
    blocking(&app, move |state| {
        let _guard = state.lock_settings();
        let updated = settings::update(
            &state.store,
            &settings::SystemEffects { app: &handle },
            patch,
        )?;
        apply_resources(&handle, &updated);
        Ok(updated)
    })
    .await
}

/// Hands the resource settings to the governor (ADR 0021) and the voice settings to voice input
/// (push-to-talk key, models). A push-to-talk key that cannot be registered is not an error of
/// the update; `voice_status` reports it.
fn apply_resources(app: &AppHandle, settings: &AppSettings) {
    crate::voice::apply_settings(app, &settings.voice);
    if let Some(resources) = app.try_state::<ResourcesState>() {
        resources.apply_settings(settings.resources);
        crate::resources::announce_limits(app);
    }
}

#[tauri::command]
pub async fn reset_settings(app: AppHandle) -> Result<AppSettings, AppError> {
    let handle = app.clone();
    blocking(&app, move |state| {
        let _guard = state.lock_settings();
        let reset = settings::reset(&state.store, &settings::SystemEffects { app: &handle })?;
        apply_resources(&handle, &reset);
        Ok(reset)
    })
    .await
}
