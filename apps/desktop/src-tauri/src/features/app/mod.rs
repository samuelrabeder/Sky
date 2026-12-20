//! App-wide information, the main window and the tray.

use std::error::Error;

use serde::Serialize;
use tauri::{AppHandle, Manager, State};

use super::Feature;
use crate::shell;
use crate::state::AppState;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: Some(setup),
};

/// Creates the tray icon. A missing tray is survivable: window close then
/// quits the app.
fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let state = app.state::<AppState>();
    match shell::create_tray(app) {
        Ok(()) => state.set_tray_available(true),
        Err(e) => tracing::warn!("could not create tray icon: {e}"),
    }
    Ok(())
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    version: &'static str,
    /// The accelerator the global shortcut is registered with; empty while
    /// `shortcut_registered` is `false`.
    shortcut: String,
    /// `false` when the global shortcut could not be registered (taken by
    /// another app, or unsupported by the session type).
    shortcut_registered: bool,
    /// Startup problems worth showing to the user.
    warnings: Vec<String>,
}

#[tauri::command]
pub fn app_info(state: State<'_, AppState>) -> AppInfo {
    let registered = state.shortcut_registered();
    AppInfo {
        version: env!("CARGO_PKG_VERSION"),
        // Only an accelerator that is actually registered is reported.
        shortcut: if registered {
            state.active_hotkey()
        } else {
            String::new()
        },
        shortcut_registered: registered,
        warnings: state.warnings(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_info_serializes_camel_case() {
        let json = serde_json::to_value(AppInfo {
            version: "1.2.3",
            shortcut: "X".into(),
            shortcut_registered: true,
            warnings: vec!["w".into()],
        })
        .unwrap();
        assert_eq!(
            json,
            serde_json::json!({
                "version": "1.2.3",
                "shortcut": "X",
                "shortcutRegistered": true,
                "warnings": ["w"],
            })
        );
    }
}
