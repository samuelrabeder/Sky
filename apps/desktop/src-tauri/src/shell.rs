//! Window, tray and global shortcut behaviour.

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Window, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

use crate::state::AppState;

pub const MAIN_WINDOW: &str = "main";

/// Argument the login item passes, so a start at login can stay hidden.
pub const AUTOSTART_ARG: &str = "--autostarted";

/// Whether the process was started by the login item.
pub fn started_by_autostart(mut args: impl Iterator<Item = String>) -> bool {
    args.any(|a| a == AUTOSTART_ARG)
}

/// Hides the main window (the app keeps running in the tray).
pub fn hide_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        if let Err(e) = window.hide() {
            tracing::warn!("failed to hide window: {e}");
        }
    }
}

/// What triggered a toggle; they differ in how "already showing" is judged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleSource {
    /// Global shortcut: the window may be visible but behind other windows,
    /// in which case pressing the shortcut should bring it forward.
    Shortcut,
    /// Tray click: the click itself takes focus away from the window, so
    /// focus says nothing about whether the user sees it.
    Tray,
}

/// Shows the main window and gives it keyboard focus.
pub fn show_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let result = window
        .show()
        .and_then(|_| window.unminimize())
        .and_then(|_| window.set_focus());
    if let Err(e) = result {
        tracing::warn!("failed to show window: {e}");
    }
    // The Dot follows the user to the monitor they are working on.
    crate::features::dot::place_on_active_monitor(app);
}

pub fn toggle_main_window(app: &AppHandle, source: ToggleSource) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let visible = window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(false);
    let hide = match source {
        ToggleSource::Shortcut => visible && window.is_focused().unwrap_or(false),
        ToggleSource::Tray => visible,
    };
    if hide {
        if let Err(e) = window.hide() {
            tracing::warn!("failed to hide window: {e}");
        }
    } else {
        show_main_window(app);
    }
}

/// Registers the global toggle shortcut. Failure is not fatal: another app
/// may own the combination, and Wayland sessions do not allow global key
/// grabs. The tray icon remains available in both cases.
pub fn register_toggle_shortcut(app: &AppHandle, accelerator: &str) -> Result<(), String> {
    app.global_shortcut()
        .on_shortcut(accelerator, |app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                toggle_main_window(app, ToggleSource::Shortcut);
            }
        })
        .map_err(|e| e.to_string())
}

/// Replaces the registered shortcut. If the new one cannot be registered the
/// previous one (when it was active) is registered again.
pub fn switch_toggle_shortcut(
    app: &AppHandle,
    previous: &str,
    previous_registered: bool,
    next: &str,
) -> Result<(), String> {
    if previous_registered {
        if let Err(e) = app.global_shortcut().unregister(previous) {
            tracing::warn!("could not unregister global shortcut {previous}: {e}");
        }
    }
    match register_toggle_shortcut(app, next) {
        Ok(()) => Ok(()),
        Err(e) => {
            if previous_registered {
                if let Err(restore) = register_toggle_shortcut(app, previous) {
                    tracing::warn!("could not restore global shortcut {previous}: {restore}");
                }
            }
            Err(e)
        }
    }
}

pub fn create_tray(app: &AppHandle) -> tauri::Result<()> {
    let toggle = MenuItem::with_id(app, "toggle", "Show / Hide Sky", true, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", "Stop all generation", true, None::<&str>)?;
    let emergency = MenuItem::with_id(
        app,
        "emergency-stop",
        "Emergency stop (block all actions)",
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(app, "quit", "Quit Sky", true, None::<&str>)?;
    let menu = Menu::with_items(
        app,
        &[
            &toggle,
            &stop,
            &emergency,
            &PredefinedMenuItem::separator(app)?,
            &quit,
        ],
    )?;

    let mut builder = TrayIconBuilder::with_id("sky-tray")
        .tooltip("Sky")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "toggle" => toggle_main_window(app, ToggleSource::Tray),
            "stop" => {
                app.state::<AppState>().abort_all();
            }
            "emergency-stop" => {
                crate::permissions::trigger_emergency_stop(&app.state::<AppState>());
                show_main_window(app);
            }
            "quit" => {
                app.state::<AppState>().abort_everything();
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                toggle_main_window(tray.app_handle(), ToggleSource::Tray);
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

/// Closing the window hides it and Sky keeps running in the tray. Without a
/// tray there would be no way to bring the window back, so closing quits.
pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event {
        if window.label() != MAIN_WINDOW {
            return;
        }
        let has_tray = window
            .try_state::<AppState>()
            .is_none_or(|state| state.tray_available());
        if has_tray {
            api.prevent_close();
            let _ = window.hide();
        } else {
            if let Some(state) = window.try_state::<AppState>() {
                state.abort_everything();
            }
            // Without a tray, closing the chat quits Sky; the Dot must not keep it alive.
            crate::features::dot::close(window.app_handle());
        }
    }
}

/// Windows keeps Sky out of the taskbar (it lives in the tray). Elsewhere the
/// window stays listed: macOS already hides the app via its activation
/// policy, and on Linux a missing tray host would leave no way back.
#[cfg(windows)]
pub fn hide_from_taskbar(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MAIN_WINDOW) {
        if let Err(e) = window.set_skip_taskbar(true) {
            tracing::warn!("could not hide window from taskbar: {e}");
        }
    }
}

/// Whether the webview may navigate to `url`. Only the app's own origin is
/// allowed: `tauri://localhost` (Linux, macOS) and `http(s)://tauri.localhost`
/// (Windows), plus the origin of `dev_url` when one is given (debug builds
/// pass `build.devUrl`). Everything else, such as a link or URL dropped onto
/// the window, is refused, so remote content never runs with IPC access.
pub fn navigation_allowed(url: &url::Url, dev_url: Option<&url::Url>) -> bool {
    let host = url.host_str();
    let own = match url.scheme() {
        "tauri" => host == Some("localhost"),
        "http" | "https" => host == Some("tauri.localhost"),
        _ => false,
    };
    own || dev_url.is_some_and(|dev| {
        url.scheme() == dev.scheme()
            && host == dev.host_str()
            && url.port_or_known_default() == dev.port_or_known_default()
    })
}

/// A plugin that applies [`navigation_allowed`] to every navigation of every
/// webview. Blocked targets are logged in debug builds by scheme and host
/// only; paths and queries can carry private data.
pub fn navigation_guard<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("sky-navigation-guard")
        .on_navigation(|webview, url| {
            let dev_url = if cfg!(debug_assertions) {
                webview.config().build.dev_url.as_ref()
            } else {
                None
            };
            let allowed = navigation_allowed(url, dev_url);
            if !allowed && cfg!(debug_assertions) {
                tracing::warn!(
                    "blocked navigation to {}://{}",
                    url.scheme(),
                    url.host_str().unwrap_or("")
                );
            }
            allowed
        })
        .build()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(s: &str) -> url::Url {
        url::Url::parse(s).unwrap()
    }

    #[test]
    fn navigation_is_limited_to_the_app_origin() {
        for ok in [
            "tauri://localhost",
            "tauri://localhost/index.html#x",
            "http://tauri.localhost/",
            "https://tauri.localhost/assets/a.js?v=1",
        ] {
            assert!(navigation_allowed(&url(ok), None), "{ok}");
        }
        for bad in [
            "https://example.com/",
            "http://localhost:1420/",
            "tauri://evil",
            "https://tauri.localhost.example.com/",
            "http://evil.tauri.localhost/",
            "file:///etc/passwd",
            "about:blank",
            "data:text/html,<p>x</p>",
            "javascript:alert(1)",
            "ws://tauri.localhost/",
        ] {
            assert!(!navigation_allowed(&url(bad), None), "{bad}");
        }
    }

    #[test]
    fn the_dev_server_origin_is_allowed_only_when_given() {
        let dev = url("http://localhost:1420");
        assert!(navigation_allowed(
            &url("http://localhost:1420/"),
            Some(&dev)
        ));
        assert!(navigation_allowed(
            &url("http://localhost:1420/src/main.tsx?t=1"),
            Some(&dev)
        ));
        for bad in [
            "http://localhost:1421/",
            "https://localhost:1420/",
            "http://127.0.0.1:1420/",
            "http://localhost/",
        ] {
            assert!(!navigation_allowed(&url(bad), Some(&dev)), "{bad}");
        }
        assert!(!navigation_allowed(&url("http://localhost:1420/"), None));
    }

    #[test]
    fn autostart_argument_is_detected() {
        let args = |v: &[&str]| v.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert!(started_by_autostart(
            args(&["sky", AUTOSTART_ARG]).into_iter()
        ));
        assert!(!started_by_autostart(args(&["sky"]).into_iter()));
        assert!(!started_by_autostart(
            args(&["sky", "--autostarted-not"]).into_iter()
        ));
    }
}
