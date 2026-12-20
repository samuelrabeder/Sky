//! The permission system's glue between [`sky_permissions::Broker`] and the
//! window: the types the window sees, error mapping, the question notifier
//! and the emergency stop. The IPC commands are in
//! `features/permissions`. Questions reach the window over a
//! [`Channel`](tauri::ipc::Channel) the window opens, so no event
//! permission is needed in the capability file.

use serde::Serialize;
use sky_permissions::{BrokerError, Capability, PendingPrompt, PolicyView, Risk, Scope};
use tauri::{AppHandle, Manager};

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
}

pub fn overview(state: &AppState) -> PermissionOverview {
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
        let o = overview(&s);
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
        let policies = overview(&s).policies;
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
    fn emergency_stop_blocks_and_resume_lifts() {
        let s = state();
        trigger_emergency_stop(&s);
        assert!(overview(&s).stopped);
        s.permissions.resume();
        assert!(!overview(&s).stopped);
    }
}
