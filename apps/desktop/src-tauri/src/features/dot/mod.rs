//! The Sky Dot (V6-3): a small window at the top centre of the active monitor
//! that shows what Sky is doing. Transparent, undecorated, always on top, out
//! of the taskbar and never focusable, so it cannot take the keyboard from the
//! app the user is working in. A click brings the chat window forward.
//!
//! The main window reports the state (`dot_set_state`); the Dot reads it once
//! (`dot_state`) and then follows `sky://dot` events sent to its window only.

use std::error::Error;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, State, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder,
};

use super::Feature;
use crate::shell;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: Some(setup),
};

/// Label of the Dot window; `capabilities/dot.json` is bound to it.
pub const DOT_WINDOW: &str = "dot";
/// Event the Dot window listens to; sent to that window only.
pub const DOT_EVENT: &str = "sky://dot";
/// Window edge in logical pixels: the 40 px Dot plus room for its rings.
pub const WINDOW_SIZE: f64 = 56.0;
/// Gap between the top of the usable screen area and the Dot itself.
const TOP_GAP: f64 = 13.0;

/// What the Dot shows (V6 brief). Voice states are set once voice input lands
/// (V6-4); the chat sets the others.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DotState {
    #[default]
    Idle,
    Armed,
    Listening,
    Typing,
    Thinking,
    Working,
    Writing,
    Speaking,
    Paused,
    Error,
}

/// What the microphone code reports. While the microphone is open the Dot shows this, whatever
/// the chat window says: the Dot is the privacy indicator for the microphone, so a webview
/// that is wrong, slow or compromised must not be able to show "idle" while audio is captured
/// (security review R-28).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Microphone {
    /// Recording a dictation. (Waiting for a wake word, `armed`, joins with V6-5.)
    Listening,
}

impl From<Microphone> for DotState {
    fn from(m: Microphone) -> Self {
        match m {
            Microphone::Listening => DotState::Listening,
        }
    }
}

#[derive(Default)]
struct Shown {
    /// Reported by the chat window.
    chat: DotState,
    /// Reported by the capture code; wins over `chat` while set.
    microphone: Option<Microphone>,
}

impl Shown {
    fn effective(&self) -> DotState {
        self.microphone.map_or(self.chat, DotState::from)
    }
}

/// The current state, shared by the commands.
#[derive(Default)]
pub struct DotStore(Mutex<Shown>);

impl DotStore {
    fn lock(&self) -> std::sync::MutexGuard<'_, Shown> {
        self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The state to show.
    fn get(&self) -> DotState {
        self.lock().effective()
    }

    /// The chat window's state. Returns the state to show when that changed.
    fn set(&self, state: DotState) -> Option<DotState> {
        let mut shown = self.lock();
        let before = shown.effective();
        shown.chat = state;
        let after = shown.effective();
        (before != after).then_some(after)
    }

    /// The microphone code's state (`None`: the microphone is closed). Returns the state to show
    /// when that changed.
    fn set_microphone(&self, microphone: Option<Microphone>) -> Option<DotState> {
        let mut shown = self.lock();
        let before = shown.effective();
        shown.microphone = microphone;
        let after = shown.effective();
        (before != after).then_some(after)
    }
}

/// Called by the capture code (not by the webview) when the microphone opens or closes.
pub fn set_microphone(app: &AppHandle, microphone: Option<Microphone>) {
    let Some(store) = app.try_state::<DotStore>() else {
        return;
    };
    if let Some(state) = store.set_microphone(microphone) {
        if let Err(e) = app.emit_to(DOT_WINDOW, DOT_EVENT, state) {
            tracing::debug!("Dot not reachable: {e}");
        }
    }
}

/// Creates the Dot window. A Dot that cannot be created is survivable: the
/// chat works without it.
fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    app.manage(DotStore::default());
    match create_window(app) {
        Ok(window) => place(&window),
        Err(e) => tracing::warn!("could not create the Dot window: {e}"),
    }
    Ok(())
}

fn create_window(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    WebviewWindowBuilder::new(app, DOT_WINDOW, WebviewUrl::App("dot.html".into()))
        .title("Sky Dot")
        .inner_size(WINDOW_SIZE, WINDOW_SIZE)
        // Fixed by equal size limits, not `resizable(false)`: GTK sizes a
        // non-resizable window by the web view's natural size (200 px) instead.
        .min_inner_size(WINDOW_SIZE, WINDOW_SIZE)
        .max_inner_size(WINDOW_SIZE, WINDOW_SIZE)
        .decorations(false)
        .transparent(true)
        .shadow(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .focusable(false)
        .focused(false)
        .visible_on_all_workspaces(true)
        // Every navigation is checked by the app-wide guard (`shell::navigation_guard`).
        .disable_drag_drop_handler()
        .build()
}

/// Top-left corner of the Dot window, in physical pixels, for a monitor work
/// area (`origin`, `size`, physical) and its scale factor: centred, with the
/// Dot itself `TOP_GAP` logical pixels below the top of the work area.
pub fn dot_position(origin: (i32, i32), size: (u32, u32), scale: f64) -> (i32, i32) {
    let edge = (WINDOW_SIZE * scale).round();
    let ring_room = ((WINDOW_SIZE - 40.0) / 2.0 * scale).round();
    let width = f64::from(size.0);
    let x = f64::from(origin.0) + ((width - edge) / 2.0).round();
    let y = f64::from(origin.1) + (TOP_GAP * scale).round() - ring_room;
    // Monitor coordinates fit in i32; the casts cannot truncate meaningfully.
    #[expect(clippy::cast_possible_truncation, reason = "screen coordinates")]
    (x as i32, y as i32)
}

/// Moves the Dot to the top centre of the monitor under the mouse pointer
/// (the primary monitor when that is unknown).
pub fn place(window: &WebviewWindow) {
    let app = window.app_handle();
    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|p| app.monitor_from_point(p.x, p.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(monitor) = monitor else {
        return;
    };
    let area = monitor.work_area();
    let (x, y) = dot_position(
        (area.position.x, area.position.y),
        (area.size.width, area.size.height),
        monitor.scale_factor(),
    );
    if let Err(e) = window.set_position(PhysicalPosition::new(x, y)) {
        tracing::warn!("could not place the Dot: {e}");
    }
}

/// Places the Dot on the active monitor, if it exists (the chat window was
/// just shown there, or the pointer moved to another monitor).
pub fn place_on_active_monitor(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(DOT_WINDOW) {
        place(&window);
    }
}

/// Closes the Dot (the chat window is closing for good, see
/// `shell::on_window_event`), so the app can exit with its last window.
pub fn close(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(DOT_WINDOW) {
        if let Err(e) = window.close() {
            tracing::warn!("could not close the Dot: {e}");
        }
    }
}

/// Main window: what Sky is doing now. Sent on to the Dot window only.
#[tauri::command]
pub fn dot_set_state(app: AppHandle, store: State<'_, DotStore>, state: DotState) {
    if let Some(shown) = store.set(state) {
        if let Err(e) = app.emit_to(DOT_WINDOW, DOT_EVENT, shown) {
            tracing::debug!("Dot not reachable: {e}");
        }
    }
}

/// Dot window: the current state, read once when it loads.
#[tauri::command]
pub fn dot_state(store: State<'_, DotStore>) -> DotState {
    store.get()
}

/// Dot window: the user clicked the Dot. Brings the chat window forward
/// (voice dictation on click comes with V6-4).
#[tauri::command]
pub fn dot_activate(app: AppHandle) {
    shell::show_main_window(&app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_use_the_names_of_the_v6_brief() {
        let names: Vec<String> = [
            DotState::Idle,
            DotState::Armed,
            DotState::Listening,
            DotState::Typing,
            DotState::Thinking,
            DotState::Working,
            DotState::Writing,
            DotState::Speaking,
            DotState::Paused,
            DotState::Error,
        ]
        .iter()
        .map(|s| serde_json::to_value(s).unwrap().as_str().unwrap().to_owned())
        .collect();
        assert_eq!(
            names,
            ["idle", "armed", "listening", "typing", "thinking", "working", "writing", "speaking", "paused", "error"]
        );
        assert!(serde_json::from_value::<DotState>(serde_json::json!("dancing")).is_err());
    }

    #[test]
    fn the_store_reports_changes_only() {
        let store = DotStore::default();
        assert_eq!(store.get(), DotState::Idle);
        assert_eq!(store.set(DotState::Thinking), Some(DotState::Thinking));
        assert_eq!(store.set(DotState::Thinking), None);
        assert_eq!(store.get(), DotState::Thinking);
    }

    #[test]
    fn an_open_microphone_cannot_be_hidden_by_the_chat_window() {
        let store = DotStore::default();
        store.set(DotState::Thinking);
        assert_eq!(store.set_microphone(Some(Microphone::Listening)), Some(DotState::Listening));
        assert_eq!(store.get(), DotState::Listening);

        // The webview says idle, error, thinking ...: nothing changes while the microphone is open.
        for state in [DotState::Idle, DotState::Error, DotState::Thinking, DotState::Speaking] {
            assert_eq!(store.set(state), None, "{state:?} must not replace the microphone state");
            assert_eq!(store.get(), DotState::Listening);
        }

        // Closing the microphone shows what the chat window last said.
        assert_eq!(store.set_microphone(None), Some(DotState::Speaking));
        assert_eq!(store.set(DotState::Idle), Some(DotState::Idle));
    }

    #[test]
    fn closing_the_microphone_reports_once() {
        let store = DotStore::default();
        assert_eq!(store.set_microphone(Some(Microphone::Listening)), Some(DotState::Listening));
        assert_eq!(store.set_microphone(Some(Microphone::Listening)), None);
        assert_eq!(store.set_microphone(None), Some(DotState::Idle));
        assert_eq!(store.set_microphone(None), None);
    }

    #[test]
    fn the_dot_sits_centred_below_the_top_of_its_monitor() {
        // 1920x1080 at scale 1: window 56 wide, centred; Dot 13 px below the top, ring room 8 px.
        assert_eq!(dot_position((0, 0), (1920, 1080), 1.0), (932, 5));
        // A second monitor to the right, below a 32 px panel, at scale 2.
        assert_eq!(dot_position((1920, 32), (2560, 1408), 2.0), (1920 + 1224, 32 + 26 - 16));
        // A monitor left of the primary one has negative coordinates.
        assert_eq!(dot_position((-1280, 0), (1280, 1024), 1.0), (-1280 + 612, 5));
    }
}
