//! The permission system's glue between [`sky_permissions::Broker`] and the
//! window: the types the window sees, error mapping, the question notifier
//! and the emergency stop. The IPC commands are in
//! `features/permissions`. Questions reach the window over a
//! [`Channel`](tauri::ipc::Channel) the window opens, so no event
//! permission is needed in the capability file.

use std::str::FromStr;
use std::sync::Mutex;

use serde::Serialize;
use sky_permissions::{BrokerError, Capability, PendingPrompt, PolicyView, Risk, Scope};
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::error::AppError;

use crate::state::AppState;

/// Largest audit page the window may ask for.
pub const MAX_AUDIT_PAGE: u32 = 500;

/// What the window receives on its permission channel.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase", tag = "type")]
pub enum PromptEvent {
    /// A question needs an answer.
    Prompt { prompt: PendingPrompt },
    /// The emergency stop was switched on or off.
    Stopped { stopped: bool },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityInfo {
    id: Capability,
    risk: Risk,
    /// Whether "allow for this session" and "always allow" are possible.
    rememberable: bool,
}

/// Everything the permissions settings page shows.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PermissionOverview {
    capabilities: Vec<CapabilityInfo>,
    policies: Vec<PolicyView>,
    pending: Vec<PendingPrompt>,
    stopped: bool,
    /// The global shortcut that triggers the emergency stop, if one could
    /// be registered.
    stop_hotkey: Option<String>,
}

/// Global shortcuts for the emergency stop, tried in this order. The first
/// one that differs from the show/hide shortcut and that the system accepts
/// is used. Ctrl+Shift+Esc is not offered on Windows, where it opens the
/// Task Manager.
#[cfg(not(windows))]
pub const STOP_HOTKEYS: &[&str] = &[
    "CommandOrControl+Shift+Escape",
    "CommandOrControl+Alt+Shift+S",
];
#[cfg(windows)]
pub const STOP_HOTKEYS: &[&str] = &["Ctrl+Alt+Shift+S"];

/// The emergency-stop shortcut in force (`None` when none could be
/// registered, for example on Wayland or when other apps own every
/// candidate). Managed app state.
#[derive(Debug, Default)]
pub struct StopHotkey(Mutex<Option<String>>);

impl StopHotkey {
    pub fn get(&self) -> Option<String> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn set(&self, accelerator: Option<String>) {
        *self.0.lock().unwrap_or_else(|e| e.into_inner()) = accelerator;
    }

    /// Whether `accelerator` is the emergency-stop shortcut, compared as
    /// key combinations (`CommandOrControl+Shift+Escape` and
    /// `Ctrl+Shift+Escape` are the same on Linux).
    pub fn is(&self, accelerator: &str) -> bool {
        self.get()
            .is_some_and(|current| same_shortcut(&current, accelerator))
    }
}

fn same_shortcut(a: &str, b: &str) -> bool {
    match (Shortcut::from_str(a), Shortcut::from_str(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a.eq_ignore_ascii_case(b),
    }
}

/// Picks the first candidate that is not the show/hide shortcut and that
/// `register` accepts.
fn choose_stop_hotkey(
    candidates: &[&str],
    toggle: &str,
    mut register: impl FnMut(&str) -> Result<(), String>,
) -> Option<String> {
    candidates
        .iter()
        .filter(|c| !same_shortcut(c, toggle))
        .find(|c| match register(c) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("could not register the emergency-stop shortcut {c}: {e}");
                false
            }
        })
        .map(|c| (*c).to_owned())
}

/// Registers the global emergency-stop shortcut. It works while Sky is
/// hidden; the window comes to the front so the user sees the stop and
/// can resume. Failure is not fatal: the tray and Settings still offer the
/// stop, and a warning says so.
pub fn register_stop_hotkey(app: &AppHandle) {
    let toggle = app.state::<AppState>().active_hotkey();
    let chosen = choose_stop_hotkey(STOP_HOTKEYS, &toggle, |accelerator| {
        app.global_shortcut()
            .on_shortcut(accelerator, |app, _shortcut, event| {
                if event.state == ShortcutState::Pressed {
                    tracing::info!("emergency stop triggered by the global shortcut");
                    trigger_emergency_stop(&app.state::<AppState>());
                    crate::shell::show_main_window(app);
                }
            })
            .map_err(|e| e.to_string())
    });
    if chosen.is_none() {
        app.state::<AppState>().add_warning(
            "No global shortcut for the emergency stop could be registered; use the tray menu or Settings → Permissions."
                .into(),
        );
    }
    app.state::<StopHotkey>().set(chosen);
}

pub fn overview(state: &AppState, stop_hotkey: &StopHotkey) -> PermissionOverview {
    let broker = &state.permissions;
    PermissionOverview {
        capabilities: Capability::ALL
            .into_iter()
            .map(|c| CapabilityInfo {
                id: c,
                risk: c.risk(),
                rememberable: c.risk() < Risk::Critical,
            })
            .collect(),
        policies: broker.policies(),
        pending: broker.pending(),
        stopped: broker.is_stopped(),
        stop_hotkey: stop_hotkey.get(),
    }
}

pub fn broker_error(e: BrokerError) -> AppError {
    match e {
        BrokerError::Scope(_) | BrokerError::NotRememberable(_) => {
            AppError::InvalidSetting(e.to_string())
        }
        BrokerError::NoSuchPrompt | BrokerError::ChoiceNotOffered => {
            AppError::InvalidRequest(e.to_string())
        }
        BrokerError::Store(_) => AppError::SettingFailed(e.to_string()),
    }
}

pub fn parse_scope(scope: &str) -> Result<Scope, AppError> {
    scope
        .parse()
        .map_err(|e| broker_error(BrokerError::Scope(e)))
}

/// Connects the broker to the window: questions go to the window's channel
/// and bring the window to the front. Without a listening window a question
/// is withdrawn at once, which refuses the request.
pub fn install_notifier(app: &AppHandle) {
    let handle = app.clone();
    app.state::<AppState>()
        .permissions
        .set_notifier(move |prompt: &PendingPrompt| {
            let state = handle.state::<AppState>();
            let delivered = state.send_prompt_event(PromptEvent::Prompt {
                prompt: prompt.clone(),
            });
            if delivered {
                crate::shell::show_main_window(&handle);
            } else {
                state.permissions.cancel_prompt(prompt.id);
            }
        });
}

/// Stops everything at once: running chats and downloads are aborted and
/// every permission request is refused until [`resume_permissions`].
pub fn trigger_emergency_stop(state: &AppState) {
    state.permissions.emergency_stop();
    state.abort_everything();
    state.send_prompt_event(PromptEvent::Stopped { stopped: true });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sky_permissions::{Mode, Request};

    use super::*;
    use crate::secrets::MemoryStore;

    fn state() -> AppState {
        AppState::new(None, None, None, Arc::new(MemoryStore::default()))
    }

    #[test]
    fn prompt_events_serialise_with_a_type_tag() {
        let json = serde_json::to_value(PromptEvent::Stopped { stopped: true }).unwrap();
        assert_eq!(
            json,
            serde_json::json!({"type": "stopped", "stopped": true})
        );
    }

    #[test]
    fn overview_lists_every_capability_and_marks_critical_ones() {
        let s = state();
        let o = overview(&s, &StopHotkey::default());
        assert_eq!(o.capabilities.len(), Capability::ALL.len());
        let shell = o
            .capabilities
            .iter()
            .find(|c| c.id == Capability::ShellExecute)
            .unwrap();
        assert!(!shell.rememberable);
        let json = serde_json::to_value(&o).unwrap();
        assert_eq!(json["capabilities"][0]["id"], "screen.capture");
        assert_eq!(json["stopped"], false);
    }

    #[test]
    fn broker_errors_map_to_ipc_codes() {
        assert_eq!(
            broker_error(BrokerError::NotRememberable(Capability::ShellExecute)).code(),
            "invalidSetting"
        );
        assert_eq!(
            broker_error(BrokerError::NoSuchPrompt).code(),
            "invalidRequest"
        );
        assert_eq!(
            broker_error(BrokerError::Store("x".into())).code(),
            "settingFailed"
        );
        assert_eq!(parse_scope("nope").unwrap_err().code(), "invalidSetting");
        assert_eq!(
            parse_scope("path:../x").unwrap_err().code(),
            "invalidSetting"
        );
    }

    #[test]
    fn decisions_are_stored_in_the_settings_database() {
        let dir = tempfile::tempdir().unwrap();
        {
            let s = AppState::new(
                None,
                None,
                Some(dir.path()),
                Arc::new(MemoryStore::default()),
            );
            s.permissions
                .set_policy(Capability::AudioRecord, Scope::Any, Mode::DenyAlways)
                .unwrap();
        }
        let s = AppState::new(
            None,
            None,
            Some(dir.path()),
            Arc::new(MemoryStore::default()),
        );
        let policies = overview(&s, &StopHotkey::default()).policies;
        assert_eq!(policies.len(), 1);
        assert_eq!(policies[0].mode, Mode::DenyAlways);
    }

    #[test]
    fn without_a_window_questions_are_refused() {
        let s = state();
        assert!(!s.send_prompt_event(PromptEvent::Stopped { stopped: false }));
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        // No notifier installed (no window): the broker refuses instead of
        // waiting forever.
        let denied = rt
            .block_on(s.permissions.authorize(Request::new(
                Capability::FileRead,
                Scope::Path(if cfg!(windows) { "C:/a" } else { "/a" }.into()),
            )))
            .unwrap_err();
        assert_eq!(denied.reason, sky_permissions::Reason::NoPrompter);
    }

    #[test]
    fn the_stop_hotkey_skips_the_toggle_shortcut_and_refused_candidates() {
        let mut tried = Vec::new();
        let chosen = choose_stop_hotkey(
            &["Ctrl+Shift+Escape", "Ctrl+Alt+F1", "Ctrl+Alt+Shift+S"],
            "Control+Shift+Escape",
            |c| {
                tried.push(c.to_owned());
                if c == "Ctrl+Alt+F1" {
                    Err("taken".into())
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(chosen.as_deref(), Some("Ctrl+Alt+Shift+S"));
        assert_eq!(tried, ["Ctrl+Alt+F1", "Ctrl+Alt+Shift+S"]);
        assert_eq!(
            choose_stop_hotkey(&["Ctrl+Alt+F1"], "", |_| Err("x".into())),
            None
        );
    }

    #[test]
    fn every_stop_hotkey_is_valid_and_differs_from_the_default_toggle() {
        for c in STOP_HOTKEYS {
            crate::settings::check_accelerator(c).unwrap();
            assert!(!same_shortcut(c, sky_store::DEFAULT_HOTKEY), "{c}");
        }
    }

    #[test]
    fn the_overview_reports_the_stop_hotkey() {
        let s = state();
        let hotkey = StopHotkey::default();
        assert!(serde_json::to_value(overview(&s, &hotkey)).unwrap()["stopHotkey"].is_null());
        hotkey.set(Some("CommandOrControl+Shift+Escape".into()));
        assert!(hotkey.is("CommandOrControl+Shift+Escape"));
        assert!(!hotkey.is("CommandOrControl+Shift+Space"));
        assert_eq!(
            serde_json::to_value(overview(&s, &hotkey)).unwrap()["stopHotkey"],
            "CommandOrControl+Shift+Escape"
        );
    }

    #[test]
    fn emergency_stop_blocks_and_resume_lifts() {
        let s = state();
        trigger_emergency_stop(&s);
        assert!(overview(&s, &StopHotkey::default()).stopped);
        s.permissions.resume();
        assert!(!overview(&s, &StopHotkey::default()).stopped);
    }
}
