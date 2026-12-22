//! Permission questions, stored decisions, the audit log and the emergency
//! stop. The logic lives in [`crate::permissions`] and the
//! `sky-permissions` broker.

use std::error::Error;

use sky_permissions::{AuditEntry, BrokerError, Capability, Choice, Mode};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, State};

use super::Feature;
use crate::error::AppError;
use crate::permissions::{
    broker_error, overview, parse_scope, resume, trigger_emergency_stop, PermissionOverview,
    PromptEvent, StopHotkey, MAX_AUDIT_PAGE,
};
use crate::state::AppState;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: Some(setup),
};

/// Connects the broker to the window, so questions can be asked, and
/// registers the emergency-stop shortcut. Runs after the settings feature,
/// so the show/hide shortcut is already known and keeps its combination.
fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    crate::permissions::install_notifier(app);
    crate::permissions::install_stop(app);
    app.manage(StopHotkey::default());
    crate::permissions::register_stop_hotkey(app);
    Ok(())
}

/// Subscribes the window to permission questions. Questions already waiting
/// are sent at once, so a reloaded window does not lose them.
#[tauri::command]
pub fn watch_permission_prompts(state: State<'_, AppState>, on_event: Channel<PromptEvent>) {
    state.set_prompt_channel(on_event);
    state.send_prompt_event(PromptEvent::Stopped {
        stopped: state.permissions.is_stopped(),
    });
    for prompt in state.permissions.pending() {
        state.send_prompt_event(PromptEvent::Prompt { prompt });
    }
}

#[tauri::command]
pub fn permission_overview(
    state: State<'_, AppState>,
    hotkey: State<'_, StopHotkey>,
) -> PermissionOverview {
    overview(&state, &hotkey)
}

#[tauri::command]
pub fn resolve_permission_prompt(
    state: State<'_, AppState>,
    prompt_id: u64,
    choice: Choice,
) -> Result<(), AppError> {
    state
        .permissions
        .resolve(prompt_id, choice)
        .map_err(broker_error)
}

/// Runs a broker change that may write the database off the async runtime.
async fn change(
    app: &AppHandle,
    f: impl FnOnce(&AppState) -> Result<(), BrokerError> + Send + 'static,
) -> Result<PermissionOverview, AppError> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let state = app.state::<AppState>();
        f(&state).map_err(broker_error)?;
        crate::voice::VoiceState::enforce_permit(&app);
        Ok(overview(&state, &app.state::<StopHotkey>()))
    })
    .await
    .map_err(|e| AppError::SettingFailed(format!("background task failed: {e}")))?
}

#[tauri::command]
pub async fn set_permission(
    app: AppHandle,
    capability: Capability,
    scope: String,
    mode: Mode,
) -> Result<PermissionOverview, AppError> {
    let scope = parse_scope(&scope)?;
    change(&app, move |s| {
        s.permissions.set_policy(capability, scope, mode)
    })
    .await
}

#[tauri::command]
pub async fn revoke_permission(
    app: AppHandle,
    capability: Capability,
    scope: String,
) -> Result<PermissionOverview, AppError> {
    let scope = parse_scope(&scope)?;
    change(&app, move |s| {
        s.permissions.revoke(capability, &scope).map(|_| ())
    })
    .await
}

/// Removes every allow; refusals and "always ask" entries stay.
#[tauri::command]
pub async fn revoke_all_permissions(app: AppHandle) -> Result<PermissionOverview, AppError> {
    change(&app, |s| s.permissions.revoke_all_allows().map(|_| ())).await
}

/// Removes every stored decision of every kind.
#[tauri::command]
pub async fn reset_permissions(app: AppHandle) -> Result<PermissionOverview, AppError> {
    change(&app, |s| s.permissions.reset().map(|_| ())).await
}

#[tauri::command]
pub async fn permission_audit(
    app: AppHandle,
    limit: Option<u32>,
) -> Result<Vec<AuditEntry>, AppError> {
    let limit = limit.unwrap_or(100).min(MAX_AUDIT_PAGE) as usize;
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().permissions.audit(limit))
        .await
        .map_err(|e| AppError::SettingFailed(format!("background task failed: {e}")))
}

#[tauri::command]
pub async fn clear_permission_audit(app: AppHandle) -> Result<(), AppError> {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || app.state::<AppState>().permissions.clear_audit())
        .await
        .map_err(|e| AppError::SettingFailed(format!("background task failed: {e}")))
}

#[tauri::command]
pub fn emergency_stop(
    state: State<'_, AppState>,
    hotkey: State<'_, StopHotkey>,
) -> PermissionOverview {
    trigger_emergency_stop(&state);
    overview(&state, &hotkey)
}

#[tauri::command]
pub fn resume_permissions(
    state: State<'_, AppState>,
    hotkey: State<'_, StopHotkey>,
) -> PermissionOverview {
    resume(&state);
    overview(&state, &hotkey)
}

