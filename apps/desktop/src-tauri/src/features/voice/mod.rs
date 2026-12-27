//! Voice input: dictation by click or by holding a key. The logic lives in [`crate::voice`];
//! events reach the frontend on the bus (`voice.*`).

use std::error::Error;

use tauri::{AppHandle, Manager, State};

use super::{blocking, Feature};
use crate::error::AppError;
use crate::speech_model::{ModelStatus, SpeechModel};
use crate::voice::{self, HotkeyCheck, VoiceState, VoiceStatus};

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: Some(setup),
};

fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    voice::setup(app);
    Ok(())
}

#[tauri::command]
pub fn voice_status(voice: State<'_, VoiceState>) -> VoiceStatus {
    voice.status()
}

/// Click on the microphone: starts a recording, or ends the running one and delivers the text as
/// `voice.transcript`. Refused while voice input is off, the microphone is denied in the
/// permissions or the emergency stop is active. The first recording loads the models, which takes a few seconds; the call returns when recording has begun.
#[tauri::command]
pub async fn voice_toggle(app: AppHandle) -> Result<(), AppError> {
    let handle = app.clone();
    blocking(&app, move |_| {
        handle.state::<VoiceState>().toggle().map_err(|e| {
            tracing::warn!("dictation could not start: {e}");
            AppError::InvalidRequest(voice::user_message(&e))
        })
    })
    .await
}

/// Throws the running recording away (Esc); no text is delivered.
#[tauri::command]
pub fn voice_cancel(voice: State<'_, VoiceState>) {
    voice.cancel();
}

/// Checks a push-to-talk key before it is saved: valid, not Sky's own key, handed out by the
/// system. Suggests another one when it is not.
#[tauri::command]
pub async fn voice_check_hotkey(app: AppHandle, accelerator: String) -> Result<HotkeyCheck, AppError> {
    let handle = app.clone();
    blocking(&app, move |_| Ok(voice::check_hotkey(&handle, accelerator.trim()))).await
}

/// Whether the speech model is there, what a download brings and under which licences.
#[tauri::command]
pub async fn voice_model_status(app: AppHandle) -> Result<ModelStatus, AppError> {
    let handle = app.clone();
    blocking(&app, move |_| Ok(handle.state::<SpeechModel>().status())).await
}

/// Starts the download, or checks and repairs a model that is there. Returns at once; progress
/// and result arrive as `voice.model`.
#[tauri::command]
pub async fn voice_model_install(app: AppHandle) -> Result<(), AppError> {
    if !voice::AVAILABLE {
        return Err(AppError::InvalidRequest(
            "this build of Sky has no voice input".into(),
        ));
    }
    let handle = app.clone();
    blocking(&app, move |_| -> Result<(), AppError> {
        // An open file cannot be replaced on Windows.
        handle.state::<VoiceState>().unload();
        Ok(())
    })
    .await?;
    app.state::<SpeechModel>()
        .install()
        .map_err(|e| AppError::InvalidRequest(e.to_string()))
}

/// Stops the download. What has arrived is kept and used by the next one.
#[tauri::command]
pub fn voice_model_cancel(model: State<'_, SpeechModel>) -> bool {
    model.cancel()
}

/// Deletes the speech model from the disk.
#[tauri::command]
pub async fn voice_model_remove(app: AppHandle) -> Result<(), AppError> {
    let handle = app.clone();
    blocking(&app, move |_| {
        handle.state::<VoiceState>().unload();
        handle
            .state::<SpeechModel>()
            .remove()
            .map_err(|e| AppError::InvalidRequest(e.to_string()))
    })
    .await
}
