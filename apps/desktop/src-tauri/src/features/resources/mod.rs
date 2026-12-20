//! Resource management (ADR 0021): memory use by category, the active
//! budgets, the plan for a model, and unloading a model by hand. The logic
//! lives in [`crate::resources`].

use std::error::Error;

use sky_providers::ProviderError;
use tauri::{AppHandle, Manager, State};

use super::Feature;
use crate::resources::{self, PlanDto, ResourceStatus, ResourcesState};
use crate::state::AppState;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: Some(setup),
};

/// Manages the resource state with the stored settings and starts the
/// governor thread, which detects the hardware first.
fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let settings = app
        .state::<AppState>()
        .store
        .settings()
        .map(|s| s.resources)
        .unwrap_or_else(|e| {
            tracing::warn!("resource settings unreadable, using defaults: {e}");
            Default::default()
        });
    app.manage(ResourcesState::new(settings));
    resources::start(app)?;
    Ok(())
}

#[tauri::command]
pub fn resource_status(resources: State<'_, ResourcesState>) -> ResourceStatus {
    resources.status()
}

/// How `model_id` would run under the active profile. `None` when the
/// provider is not a local server Sky manages, the hardware is still being
/// detected, or nothing is known about the model's size.
#[tauri::command]
pub async fn model_plan(
    state: State<'_, AppState>,
    resources: State<'_, ResourcesState>,
    provider_id: String,
    model_id: String,
) -> Result<Option<PlanDto>, ProviderError> {
    sky_providers::validate_model_name(&model_id)?;
    let provider = state.providers.get(&provider_id)?;
    if !resources::is_managed(provider.as_ref()) {
        return Ok(None);
    }
    let Some(known) =
        resources::spec_for(&resources, &provider_id, provider.as_ref(), &model_id).await
    else {
        return Ok(None);
    };
    Ok(resources.plan(&known).map(|p| PlanDto::new(&p, &known)))
}

/// Releases a model from the local server's memory; it loads again on next
/// use. Refused while Sky is using it.
#[tauri::command]
pub async fn unload_model(
    state: State<'_, AppState>,
    resources: State<'_, ResourcesState>,
    provider_id: String,
    model_id: String,
) -> Result<(), ProviderError> {
    sky_providers::validate_model_name(&model_id)?;
    let provider = state.providers.get(&provider_id)?;
    if !resources::is_managed(provider.as_ref()) {
        return Err(ProviderError::Unsupported(
            "Sky only unloads models of a server on this computer".into(),
        ));
    }
    if resources.in_use(&provider_id, &model_id) {
        return Err(ProviderError::InvalidRequest(
            "the model is answering a chat; stop it first".into(),
        ));
    }
    let manager = provider
        .model_manager()
        .ok_or_else(|| ProviderError::Unsupported("this provider cannot unload models".into()))?;
    manager.unload(&model_id).await
}
