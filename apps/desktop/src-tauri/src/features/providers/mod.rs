//! Provider configuration, status and model lists.

use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};

use sky_providers::{ModelInfo, ProviderError, ProviderInfo, ProviderPreset, ProviderStatus};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use super::{blocking, Feature};
use crate::providers::{DiscoveredProvider, ProviderEntry};
use crate::resources::{self, ResourcesState};
use crate::state::AppState;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: Some(setup),
};

/// Remote-provider consent is asked in a native dialog, outside the WebView
/// (R-08): a WebView that claims the user agreed cannot add or redirect a
/// provider to another machine on its own.
fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let handle = app.clone();
    app.state::<AppState>()
        .providers
        .set_remote_consent(move |info| confirm_remote_natively(&handle, info));
    Ok(())
}

/// One consent dialog at a time; a second request is refused at once.
static CONSENT_OPEN: AtomicBool = AtomicBool::new(false);

fn confirm_remote_natively(app: &AppHandle, info: &ProviderInfo) -> bool {
    if CONSENT_OPEN.swap(true, Ordering::AcqRel) {
        return false;
    }
    let host = crate::providers::host_of(&info.endpoint);
    let mut dialog = app
        .dialog()
        .message(format!(
            "\"{}\" sends your chats, including earlier messages, to {host}. They leave this computer. Continue only if you trust that server.",
            info.name
        ))
        .title("Send chats to another computer?")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            format!("Send to {host}"),
            "Cancel".into(),
        ));
    if let Some(window) = app.get_webview_window(crate::shell::MAIN_WINDOW) {
        dialog = dialog.parent(&window);
    }
    let agreed = dialog.blocking_show();
    CONSENT_OPEN.store(false, Ordering::Release);
    tracing::info!(agreed, "remote provider consent answered");
    agreed
}

#[tauri::command]
pub fn list_providers(state: State<'_, AppState>) -> Vec<ProviderEntry> {
    state.providers.entries()
}

#[tauri::command]
pub fn list_provider_presets() -> Vec<ProviderPreset> {
    sky_providers::presets()
}

#[tauri::command]
pub async fn add_provider(
    app: AppHandle,
    preset: String,
    name: Option<String>,
    base_url: Option<String>,
    api_key: Option<String>,
    confirm_remote: bool,
) -> Result<ProviderEntry, ProviderError> {
    blocking(&app, move |s| {
        s.providers
            .add(&preset, name, base_url, api_key, confirm_remote)
    })
    .await
}

#[tauri::command]
pub async fn update_provider(
    app: AppHandle,
    provider_id: String,
    name: Option<String>,
    base_url: Option<String>,
    confirm_remote: bool,
) -> Result<ProviderEntry, ProviderError> {
    blocking(&app, move |s| {
        s.providers
            .update(&provider_id, name, base_url, confirm_remote)
    })
    .await
}

#[tauri::command]
pub async fn set_api_key(
    app: AppHandle,
    provider_id: String,
    api_key: String,
) -> Result<ProviderEntry, ProviderError> {
    blocking(&app, move |s| {
        s.providers.set_api_key(&provider_id, &api_key)
    })
    .await
}

#[tauri::command]
pub async fn remove_provider(app: AppHandle, provider_id: String) -> Result<(), ProviderError> {
    blocking(&app, move |s| {
        s.providers.remove(&provider_id)?;
        // The limit belongs to the entry; the counts stay as history.
        if let Err(e) = s.store.set_usage_limit(&provider_id, None) {
            tracing::warn!("the monthly limit of a removed provider was kept: {e}");
        }
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn discover_local_providers() -> Vec<DiscoveredProvider> {
    crate::providers::discover_local().await
}

#[tauri::command]
pub async fn provider_status(
    state: State<'_, AppState>,
    provider_id: String,
) -> Result<ProviderStatus, ProviderError> {
    Ok(state.providers.get(&provider_id)?.status().await)
}

#[tauri::command]
pub async fn list_models(
    state: State<'_, AppState>,
    resources: State<'_, ResourcesState>,
    provider_id: String,
) -> Result<Vec<ModelInfo>, ProviderError> {
    let provider = state.providers.get(&provider_id)?;
    let mut models = provider.list_models().await?;
    // Local models report the context window Sky will request (ADR 0021).
    if resources::is_managed(provider.as_ref()) {
        resources.remember_models(&provider_id, &models);
        resources.adjust_listing(&mut models);
    }
    Ok(models)
}
