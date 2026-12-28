//! Projects: named groups of chats with their own instructions and an
//! optional folder. The data lives in `sky-store` ([`sky_store::projects`]).
//!
//! A project's folder grants nothing: the tools still ask for every access.

use sky_store::conversations::ConversationSummary;
use sky_store::projects::{Project, ProjectInput};
use tauri::AppHandle;

use super::conversations::store_error;
use super::{blocking, Feature};
use crate::error::AppError;
use crate::files;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: None,
};

/// Every project, by name.
#[tauri::command]
pub async fn list_projects(app: AppHandle) -> Result<Vec<Project>, AppError> {
    blocking(&app, |state| {
        state.store.list_projects().map_err(store_error)
    })
    .await
}

#[tauri::command]
pub async fn create_project(app: AppHandle, project: ProjectInput) -> Result<Project, AppError> {
    blocking(&app, move |state| {
        state.store.create_project(project).map_err(store_error)
    })
    .await
}

/// Replaces the name, the instructions and the folder.
#[tauri::command]
pub async fn update_project(
    app: AppHandle,
    id: String,
    project: ProjectInput,
) -> Result<Project, AppError> {
    blocking(&app, move |state| {
        state
            .store
            .update_project(&id, project)
            .map_err(store_error)
    })
    .await
}

/// Deletes the project; its chats stay, outside of any project.
#[tauri::command]
pub async fn delete_project(app: AppHandle, id: String) -> Result<(), AppError> {
    blocking(&app, move |state| {
        state.store.delete_project(&id).map_err(store_error)
    })
    .await
}

/// Moves a chat into a project; `null` takes it out.
#[tauri::command]
pub async fn set_conversation_project(
    app: AppHandle,
    id: String,
    project_id: Option<String>,
) -> Result<ConversationSummary, AppError> {
    blocking(&app, move |state| {
        state
            .store
            .set_conversation_project(&id, project_id.as_deref())
            .map_err(store_error)
    })
    .await
}

/// Shows the native folder dialog; `null` when the user cancelled.
#[tauri::command]
pub async fn pick_project_folder(app: AppHandle) -> Result<Option<String>, AppError> {
    files::pick_folder(&app).await
}
