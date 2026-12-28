//! Tool servers the user connects. The logic lives in [`crate::mcp`]; their
//! tools join a chat in the `chat` command.

use std::error::Error;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use sky_integrations::builtin::mcp::extension_factory;
use sky_integrations::{KeyringCredentialStore, LaunchRequest};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use super::Feature;
use crate::error::AppError;
use crate::mcp::{launch_text, McpState, NewServer, Server};
use crate::state::AppState;

include!("manifest.rs");

pub const FEATURE: Feature = Feature {
    manifest: MANIFEST,
    handler,
    setup: Some(setup),
};

fn setup(app: &AppHandle) -> Result<(), Box<dyn Error>> {
    let state = app.state::<AppState>();
    let dialog = app.clone();
    let (mcp, problem) = McpState::new(
        state.data_dir.as_deref(),
        state.own_data.clone(),
        Arc::new(KeyringCredentialStore::new(crate::secrets::SERVICE)),
        state.permissions.clone(),
        Arc::new(move |launch| confirm_natively(&dialog, launch)),
        extension_factory(),
    )?;
    if let Some(problem) = problem {
        state.add_warning(problem);
    }
    app.manage(mcp);
    let handle = app.clone();
    state
        .stop
        .on_stop(move || handle.state::<McpState>().stop_all())
        .keep();
    Ok(())
}

/// One start dialog at a time; a second start is refused at once.
static CONFIRM_OPEN: AtomicBool = AtomicBool::new(false);

/// Whether the window that asked for the start is in German. Only the wording
/// of the question depends on it.
static GERMAN: AtomicBool = AtomicBool::new(false);

/// The system gives the start button the keyboard, and the dialog library
/// cannot change that. A yes this soon after the question opened is the second
/// key press or click of the one that asked for it, not an answer (R-54).
const MIN_READING_TIME: Duration = Duration::from_millis(1200);

fn counts_as_yes(answer: bool, after: Duration) -> bool {
    answer && after >= MIN_READING_TIME
}

/// Asks in a dialog of the system: starting a program is more than anything
/// the web view may decide, even if it were taken over.
fn confirm_natively(app: &AppHandle, launch: &LaunchRequest) -> bool {
    let german = GERMAN.load(Ordering::Relaxed);
    let Ok(text) = launch_text(launch, german) else {
        return false;
    };
    if CONFIRM_OPEN.swap(true, Ordering::AcqRel) {
        return false;
    }
    let name = &launch.integration_name;
    let (title, message, start, cancel) = if german {
        (
            "Diesen Werkzeug-Server starten?",
            format!("Sky startet dieses Programm für „{name}“:\n\n{text}\n\nEs läuft mit deinen Rechten und kann alles tun, was du kannst. Sky kann es weder prüfen noch einschränken. Fahre nur fort, wenn du ihm vertraust."),
            "Starten",
            "Abbrechen",
        )
    } else {
        (
            "Start this tool server?",
            format!("Sky will start this program for \"{name}\":\n\n{text}\n\nIt runs with your rights and can do anything you can. Sky cannot check or limit it. Continue only if you trust it."),
            "Start",
            "Cancel",
        )
    };
    let mut dialog = app
        .dialog()
        .message(message)
        .title(title)
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            start.into(),
            cancel.into(),
        ));
    if let Some(window) = app.get_webview_window(crate::shell::MAIN_WINDOW) {
        dialog = dialog.parent(&window);
    }
    let opened = Instant::now();
    let answer = dialog.blocking_show();
    let agreed = counts_as_yes(answer, opened.elapsed());
    CONFIRM_OPEN.store(false, Ordering::Release);
    tracing::info!(agreed, answer, "tool server start answered");
    agreed
}

/// Every connected server with its state and tools.
#[tauri::command]
pub async fn mcp_servers(mcp: State<'_, McpState>) -> Result<Vec<Server>, AppError> {
    Ok(mcp.servers().await)
}

/// Saves a server and returns its id. It does not start.
#[tauri::command]
pub async fn mcp_add(mcp: State<'_, McpState>, server: NewServer) -> Result<String, AppError> {
    mcp.add(server).await
}

/// Stops a server and deletes it, its stored values and the permissions
/// remembered for its tools.
#[tauri::command]
pub async fn mcp_remove(mcp: State<'_, McpState>, id: String) -> Result<(), AppError> {
    mcp.remove(&id).await
}

/// Asks in a system dialog, in German or English, and starts the server.
/// `false` when the user said no or stopped it.
#[tauri::command]
pub async fn mcp_start(
    mcp: State<'_, McpState>,
    id: String,
    german: bool,
) -> Result<bool, AppError> {
    GERMAN.store(german, Ordering::Relaxed);
    mcp.start(&id).await
}

#[tauri::command]
pub async fn mcp_stop(mcp: State<'_, McpState>, id: String) -> Result<(), AppError> {
    mcp.stop(&id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_before_the_question_could_be_read_is_a_no() {
        for (answer, millis, agreed) in [
            (true, 0, false),
            (true, 1199, false),
            (true, 1200, true),
            (false, 5000, false),
        ] {
            assert_eq!(counts_as_yes(answer, Duration::from_millis(millis)), agreed);
        }
    }
}
