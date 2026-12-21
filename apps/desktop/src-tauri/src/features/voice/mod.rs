//! Voice input: dictation by click or by holding a key. The logic lives in [`crate::voice`];
//! events reach the frontend on the bus (`voice.*`).

use std::error::Error;

use tauri::{AppHandle, Manager, State};

use super::{blocking, Feature};
use crate::error::AppError;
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
/// `voice.transcript`. Refused while voice input is off in the settings. The first recording
/// loads the models, which takes a few seconds; the call returns when recording has begun.
#[tauri::command]
pub async fn voice_toggle(app: AppHandle) -> Result<(), AppError> {
    let handle = app.clone();
    blocking(&app, move |_| {
        let voice = handle.state::<VoiceState>();
        if !voice.is_enabled() {
            return Err(AppError::InvalidRequest(
                "voice input is off; turn it on in the settings".into(),
            ));
        }
        voice.toggle().map_err(|e| {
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
