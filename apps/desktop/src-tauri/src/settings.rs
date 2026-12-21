//! Saving settings: validation, side effects with rollback, persistence.
//!
//! A change is applied in three steps: validate everything, run the side
//! effects of the settings that actually change (global shortcut, autostart,
//! always-on-top), then write the database. If any step fails, the effects
//! that already ran are undone and nothing is written, so the stored value,
//! the running app and the operating system never disagree.

use std::str::FromStr;

use sky_store::{AppSettings, SettingsPatch, Store, StoreError, DEFAULT_HOTKEY};
use tauri::{AppHandle, Manager};
use tauri_plugin_autostart::ManagerExt as _;
use tauri_plugin_global_shortcut::{Code, GlobalShortcutExt, Modifiers, Shortcut};

use crate::error::AppError;
use crate::shell;
use crate::state::AppState;

/// What changing a setting does outside the database.
pub trait Effects {
    /// The accelerator currently in force.
    fn active_hotkey(&self) -> String;
    /// Whether `accelerator` is a valid Tauri accelerator.
    fn check_hotkey(&self, accelerator: &str) -> Result<(), String>;
    /// Whether the global shortcut is currently registered with the system.
    fn shortcut_registered(&self) -> bool;
    /// Switches the global shortcut. On failure the previous one stays (or is
    /// restored) and the active hotkey is unchanged. If the previous one
    /// cannot be restored either, nothing is registered and the active hotkey
    /// and registered flag say so.
    fn set_hotkey(&self, accelerator: &str) -> Result<(), String>;
    /// Unregisters the global shortcut and records `accelerator` as the
    /// hotkey that is in force but not registered.
    fn drop_hotkey(&self, accelerator: &str);
    /// Records a problem for the user to see.
    fn warn(&self, message: String);
    fn set_autostart(&self, enabled: bool) -> Result<(), String>;
    fn set_always_on_top(&self, enabled: bool) -> Result<(), String>;
}

enum Undo {
    /// The hotkey that was in force and whether it was registered.
    Hotkey(String, bool),
    Autostart(bool),
    AlwaysOnTop(bool),
}

pub fn store_error(e: StoreError) -> AppError {
    match e {
        StoreError::Invalid(m) => AppError::InvalidSetting(m),
        StoreError::ReadOnly(_) | StoreError::Database(_) => AppError::SettingFailed(e.to_string()),
    }
}

/// Applies `patch`: returns the stored result or an error with nothing
/// changed.
pub fn update(
    store: &Store,
    fx: &dyn Effects,
    patch: SettingsPatch,
) -> Result<AppSettings, AppError> {
    let patch = patch.validated().map_err(store_error)?;
    let wanted = patch.clone();
    commit(store, fx, &wanted, move |s| s.update(patch))
}

/// Restores theme, hotkey, autostart, always-on-top, the default chat model
/// and the system prompt, including the side effects. `firstRunCompleted` is kept.
///
/// If the default shortcut cannot be registered (another app owns it), the
/// other settings are still reset, the shortcut stays unregistered and a
/// warning is recorded.
pub fn reset(store: &Store, fx: &dyn Effects) -> Result<AppSettings, AppError> {
    let defaults = AppSettings::default();
    let wanted = SettingsPatch {
        hotkey: Some(defaults.hotkey.clone()),
        autostart: Some(defaults.autostart),
        always_on_top: Some(defaults.always_on_top),
        ..SettingsPatch::default()
    };
    match commit(store, fx, &wanted, Store::reset) {
        Err(AppError::InvalidSetting(m)) if m.starts_with("hotkey:") => {
            let without_hotkey = SettingsPatch {
                hotkey: None,
                ..wanted
            };
            let settings = commit(store, fx, &without_hotkey, Store::reset)?;
            fx.drop_hotkey(&defaults.hotkey);
            fx.warn(format!(
                "The default shortcut {} could not be registered ({}); the other settings were reset and the global shortcut is off.",
                defaults.hotkey,
                m.trim_start_matches("hotkey:").trim()
            ));
            Ok(settings)
        }
        other => other,
    }
}

fn commit(
    store: &Store,
    fx: &dyn Effects,
    wanted: &SettingsPatch,
    persist: impl FnOnce(&Store) -> Result<AppSettings, StoreError>,
) -> Result<AppSettings, AppError> {
    // Refuse before touching the system when the database cannot be written.
    if let Some(reason) = store.read_only_reason() {
        return Err(AppError::SettingFailed(format!(
            "settings cannot be changed: {reason}"
        )));
    }
    if let Some(hotkey) = &wanted.hotkey {
        fx.check_hotkey(hotkey)
            .map_err(|e| AppError::InvalidSetting(format!("hotkey: {e}")))?;
    }
    let current = store.settings().map_err(store_error)?;
    let mut undo = Vec::new();

    let step = apply_effects(fx, wanted, &current, &mut undo);
    if let Err(e) = step {
        roll_back(fx, undo);
        return Err(e);
    }
    match persist(store) {
        Ok(settings) => Ok(settings),
        Err(e) => {
            roll_back(fx, undo);
            Err(store_error(e))
        }
    }
}

fn apply_effects(
    fx: &dyn Effects,
    wanted: &SettingsPatch,
    current: &AppSettings,
    undo: &mut Vec<Undo>,
) -> Result<(), AppError> {
    if let Some(hotkey) = &wanted.hotkey {
        let active = fx.active_hotkey();
        let registered = fx.shortcut_registered();
        // Also register when the hotkey is unchanged but is not currently
        // registered (it failed at startup or a rollback lost it).
        if *hotkey != active || !registered {
            fx.set_hotkey(hotkey)
                .map_err(|e| AppError::InvalidSetting(format!("hotkey: {e}")))?;
            undo.push(Undo::Hotkey(active, registered));
        }
    }
    if let Some(enabled) = wanted.autostart.filter(|v| *v != current.autostart) {
        fx.set_autostart(enabled)
            .map_err(|e| AppError::SettingFailed(format!("autostart: {e}")))?;
        undo.push(Undo::Autostart(current.autostart));
    }
    if let Some(on_top) = wanted.always_on_top.filter(|v| *v != current.always_on_top) {
        fx.set_always_on_top(on_top)
            .map_err(|e| AppError::SettingFailed(format!("always on top: {e}")))?;
        undo.push(Undo::AlwaysOnTop(current.always_on_top));
    }
    Ok(())
}

fn roll_back(fx: &dyn Effects, undo: Vec<Undo>) {
    for step in undo.into_iter().rev() {
        let result = match step {
            Undo::Hotkey(previous, true) => fx.set_hotkey(&previous),
            Undo::Hotkey(previous, false) => {
                fx.drop_hotkey(&previous);
                Ok(())
            }
            Undo::Autostart(previous) => fx.set_autostart(previous),
            Undo::AlwaysOnTop(previous) => fx.set_always_on_top(previous),
        };
        if let Err(e) = result {
            tracing::warn!("could not undo a setting change: {e}");
        }
    }
}

/// Checks that `accelerator` parses and is safe to use as a global shortcut:
/// it needs a modifier other than Shift (Shift alone, or no modifier, would
/// hijack ordinary typing), unless the key is a function key F1 to F24.
pub fn check_accelerator(accelerator: &str) -> Result<(), String> {
    let shortcut = Shortcut::from_str(accelerator).map_err(|e| e.to_string())?;
    let function_key = matches!(
        shortcut.key,
        Code::F1
            | Code::F2
            | Code::F3
            | Code::F4
            | Code::F5
            | Code::F6
            | Code::F7
            | Code::F8
            | Code::F9
            | Code::F10
            | Code::F11
            | Code::F12
            | Code::F13
            | Code::F14
            | Code::F15
            | Code::F16
            | Code::F17
            | Code::F18
            | Code::F19
            | Code::F20
            | Code::F21
            | Code::F22
            | Code::F23
            | Code::F24
    );
    if shortcut.mods.difference(Modifiers::SHIFT).is_empty() && !function_key {
        return Err(format!(
            "{accelerator} needs a modifier key such as Ctrl, Alt or Super (Shift alone is not enough), unless it is a function key"
        ));
    }
    Ok(())
}

/// The real side effects, driven from Rust only: the webview has no
/// permission to call the autostart or shortcut plugins itself.
pub struct SystemEffects<'a> {
    pub app: &'a AppHandle,
}

impl Effects for SystemEffects<'_> {
    fn active_hotkey(&self) -> String {
        self.app.state::<AppState>().active_hotkey()
    }

    fn check_hotkey(&self, accelerator: &str) -> Result<(), String> {
        check_accelerator(accelerator)?;
        let stop = self.app.try_state::<crate::permissions::StopHotkey>();
        if stop.is_some_and(|s| s.is(accelerator)) {
            return Err(format!(
                "{accelerator} is the emergency-stop shortcut; choose another combination."
            ));
        }
        Ok(())
    }

    fn shortcut_registered(&self) -> bool {
        self.app.state::<AppState>().shortcut_registered()
    }

    fn drop_hotkey(&self, accelerator: &str) {
        let state = self.app.state::<AppState>();
        let current = state.active_hotkey();
        if state.shortcut_registered() {
            if let Err(e) = self.app.global_shortcut().unregister(current.as_str()) {
                tracing::warn!("could not unregister global shortcut {current}: {e}");
            }
        }
        state.set_active_hotkey(accelerator);
        state.set_shortcut_registered(false);
    }

    fn warn(&self, message: String) {
        self.app.state::<AppState>().add_warning(message);
    }

    fn set_hotkey(&self, accelerator: &str) -> Result<(), String> {
        let state = self.app.state::<AppState>();
        let previous = state.active_hotkey();
        let was_registered = state.shortcut_registered();
        match shell::switch_toggle_shortcut(self.app, &previous, was_registered, accelerator) {
            Ok(()) => {
                state.set_active_hotkey(accelerator);
                state.set_shortcut_registered(true);
                Ok(())
            }
            Err(e) => {
                if was_registered && !self.app.global_shortcut().is_registered(previous.as_str()) {
                    // The old shortcut could not be restored: nothing is
                    // registered, and the state must say so.
                    state.set_active_hotkey("");
                    state.set_shortcut_registered(false);
                }
                Err(e)
            }
        }
    }

    fn set_autostart(&self, enabled: bool) -> Result<(), String> {
        let autolaunch = self.app.autolaunch();
        let result = if enabled {
            autolaunch.enable()
        } else {
            autolaunch.disable()
        };
        result.map_err(|e| e.to_string())
    }

    fn set_always_on_top(&self, enabled: bool) -> Result<(), String> {
        let window = self
            .app
            .get_webview_window(shell::MAIN_WINDOW)
            .ok_or_else(|| "the main window does not exist".to_owned())?;
        window.set_always_on_top(enabled).map_err(|e| e.to_string())
    }
}

/// Brings the running app in line with the stored settings. Problems are
/// reported as warnings; none of them stops startup.
pub fn apply_at_startup(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = match state.store.settings() {
        Ok(s) => s,
        Err(e) => {
            state.add_warning(format!("Stored settings could not be read: {e}"));
            AppSettings::default()
        }
    };

    let mut active = settings.hotkey.clone();
    if let Err(e) = check_accelerator(&active) {
        state.add_warning(format!(
            "The saved shortcut {active} is not usable ({e}); using the default {DEFAULT_HOTKEY}."
        ));
        active = DEFAULT_HOTKEY.to_owned();
    }
    let mut registered = match shell::register_toggle_shortcut(app, &active) {
        Ok(()) => true,
        Err(e) => {
            tracing::warn!("could not register global shortcut {active}: {e}");
            false
        }
    };
    if !registered && active != DEFAULT_HOTKEY {
        state.add_warning(format!(
            "The saved shortcut {active} could not be registered; trying the default {DEFAULT_HOTKEY}."
        ));
        if shell::register_toggle_shortcut(app, DEFAULT_HOTKEY).is_ok() {
            active = DEFAULT_HOTKEY.to_owned();
            registered = true;
        } else {
            // Report the user's choice; `shortcutRegistered` says it is off.
        }
    }
    state.set_active_hotkey(&active);
    state.set_shortcut_registered(registered);

    let fx = SystemEffects { app };
    if let Err(e) = fx.set_always_on_top(settings.always_on_top) {
        state.add_warning(format!("Could not apply the always-on-top setting: {e}"));
    }
    // Only ever turn autostart on here (the app path may have changed after
    // an update); turning it off is the user's action in Settings.
    if settings.autostart {
        let enabled = app.autolaunch().is_enabled().unwrap_or(false);
        if !enabled {
            if let Err(e) = fx.set_autostart(true) {
                state.add_warning(format!("Could not enable start at login: {e}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Records every call; individual steps can be made to fail.
    #[derive(Default)]
    struct Fake {
        active: Mutex<String>,
        unregistered: std::sync::atomic::AtomicBool,
        warnings: Mutex<Vec<String>>,
        calls: Mutex<Vec<String>>,
        bad_hotkeys: Vec<&'static str>,
        taken_hotkeys: Vec<&'static str>,
        fail_autostart: bool,
        fail_on_top: bool,
    }

    impl Fake {
        fn new() -> Self {
            Self {
                active: Mutex::new(DEFAULT_HOTKEY.to_owned()),
                ..Self::default()
            }
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
        fn log(&self, call: String) {
            self.calls.lock().unwrap().push(call);
        }
    }

    impl Effects for Fake {
        fn active_hotkey(&self) -> String {
            self.active.lock().unwrap().clone()
        }
        fn check_hotkey(&self, a: &str) -> Result<(), String> {
            if self.bad_hotkeys.contains(&a) {
                Err(format!("{a} is not an accelerator"))
            } else {
                Ok(())
            }
        }
        fn shortcut_registered(&self) -> bool {
            !self.unregistered.load(std::sync::atomic::Ordering::Relaxed)
        }
        fn set_hotkey(&self, a: &str) -> Result<(), String> {
            self.log(format!("hotkey {a}"));
            if self.taken_hotkeys.contains(&a) {
                return Err("already taken".into());
            }
            *self.active.lock().unwrap() = a.to_owned();
            self.unregistered
                .store(false, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        }
        fn drop_hotkey(&self, a: &str) {
            self.log(format!("drop {a}"));
            *self.active.lock().unwrap() = a.to_owned();
            self.unregistered
                .store(true, std::sync::atomic::Ordering::Relaxed);
        }
        fn warn(&self, message: String) {
            self.warnings.lock().unwrap().push(message);
        }
        fn set_autostart(&self, on: bool) -> Result<(), String> {
            self.log(format!("autostart {on}"));
            if self.fail_autostart && on {
                Err("denied".into())
            } else {
                Ok(())
            }
        }
        fn set_always_on_top(&self, on: bool) -> Result<(), String> {
            self.log(format!("top {on}"));
            if self.fail_on_top {
                Err("no window".into())
            } else {
                Ok(())
            }
        }
    }

    fn patch(v: serde_json::Value) -> SettingsPatch {
        serde_json::from_value(v).unwrap()
    }

    fn store() -> Store {
        Store::open_in_memory().store
    }

    #[test]
    fn theme_changes_have_no_side_effects() {
        let (s, fx) = (store(), Fake::new());
        let out = update(&s, &fx, patch(serde_json::json!({"theme": "dark"}))).unwrap();
        assert_eq!(out.theme, sky_store::Theme::Dark);
        assert!(fx.calls().is_empty());
    }

    #[test]
    fn unchanged_values_do_not_touch_the_system() {
        let (s, fx) = (store(), Fake::new());
        update(
            &s,
            &fx,
            patch(serde_json::json!({
                "hotkey": DEFAULT_HOTKEY, "autostart": false, "alwaysOnTop": true
            })),
        )
        .unwrap();
        assert!(fx.calls().is_empty(), "{:?}", fx.calls());
    }

    #[test]
    fn changes_run_their_effects_and_are_saved() {
        let (s, fx) = (store(), Fake::new());
        let out = update(
            &s,
            &fx,
            patch(serde_json::json!({
                "hotkey": "Alt+Space", "autostart": true, "alwaysOnTop": false
            })),
        )
        .unwrap();
        assert_eq!(
            fx.calls(),
            ["hotkey Alt+Space", "autostart true", "top false"]
        );
        assert_eq!(out.hotkey, "Alt+Space");
        assert_eq!(s.settings().unwrap(), out);
        assert_eq!(fx.active_hotkey(), "Alt+Space");
    }

    #[test]
    fn invalid_hotkey_is_rejected_before_anything_runs() {
        let (s, mut fx) = (store(), Fake::new());
        fx.bad_hotkeys = vec!["Nonsense"];
        let err = update(
            &s,
            &fx,
            patch(serde_json::json!({"theme": "dark", "hotkey": "Nonsense", "autostart": true})),
        )
        .unwrap_err();
        assert_eq!(err.code(), "invalidSetting");
        assert!(fx.calls().is_empty());
        assert_eq!(s.settings().unwrap(), AppSettings::default());
    }

    #[test]
    fn empty_and_oversized_values_are_invalid_settings() {
        let (s, fx) = (store(), Fake::new());
        for bad in [
            serde_json::json!({"hotkey": ""}),
            serde_json::json!({"hotkey": "x".repeat(500)}),
            serde_json::json!({"defaultChatModel": {"providerId": "", "modelId": "m"}}),
            serde_json::json!({"systemPrompt": "x".repeat(8001)}),
        ] {
            let err = update(&s, &fx, patch(bad)).unwrap_err();
            assert_eq!(err.code(), "invalidSetting");
        }
        assert!(fx.calls().is_empty());
    }

    #[test]
    fn system_prompt_is_stored_trimmed_and_reset_clears_it() {
        let (s, fx) = (store(), Fake::new());
        let out = update(
            &s,
            &fx,
            patch(serde_json::json!({"systemPrompt": "  Be brief.  "})),
        )
        .unwrap();
        assert_eq!(out.system_prompt, "Be brief.");
        assert_eq!(s.settings().unwrap().system_prompt, "Be brief.");
        assert_eq!(reset(&s, &fx).unwrap().system_prompt, "");
    }

    #[test]
    fn a_taken_hotkey_keeps_the_old_one_and_the_old_value() {
        let (s, mut fx) = (store(), Fake::new());
        fx.taken_hotkeys = vec!["Alt+Space"];
        let err = update(
            &s,
            &fx,
            patch(serde_json::json!({"theme": "dark", "hotkey": "Alt+Space"})),
        )
        .unwrap_err();
        assert_eq!(err.code(), "invalidSetting");
        assert!(err.to_string().contains("already taken"));
        assert_eq!(fx.active_hotkey(), DEFAULT_HOTKEY);
        assert_eq!(s.settings().unwrap(), AppSettings::default());
    }

    #[test]
    fn a_later_failure_undoes_earlier_effects() {
        let (s, mut fx) = (store(), Fake::new());
        fx.fail_autostart = true;
        let err = update(
            &s,
            &fx,
            patch(serde_json::json!({"hotkey": "Alt+Space", "autostart": true})),
        )
        .unwrap_err();
        assert_eq!(err.code(), "settingFailed");
        assert!(err.to_string().contains("autostart"));
        assert_eq!(
            fx.calls(),
            [
                "hotkey Alt+Space",
                "autostart true",
                format!("hotkey {DEFAULT_HOTKEY}").as_str()
            ]
        );
        assert_eq!(fx.active_hotkey(), DEFAULT_HOTKEY);
        assert_eq!(s.settings().unwrap(), AppSettings::default());

        let (s, mut fx) = (store(), Fake::new());
        fx.fail_on_top = true;
        let err = update(
            &s,
            &fx,
            patch(serde_json::json!({"autostart": true, "alwaysOnTop": false})),
        )
        .unwrap_err();
        assert_eq!(err.code(), "settingFailed");
        assert_eq!(
            fx.calls(),
            ["autostart true", "top false", "autostart false"]
        );
        assert_eq!(s.settings().unwrap(), AppSettings::default());
    }

    #[test]
    fn a_read_only_store_blocks_changes_before_any_effect() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        drop(Store::open(&path));
        rusqlite::Connection::open(&path)
            .unwrap()
            .pragma_update(None, "user_version", sky_store::SCHEMA_VERSION + 1)
            .unwrap();
        let opened = Store::open(&path);
        assert!(opened.store.read_only_reason().is_some());
        let fx = Fake::new();
        let err = update(
            &opened.store,
            &fx,
            patch(serde_json::json!({"autostart": true})),
        )
        .unwrap_err();
        assert_eq!(err.code(), "settingFailed");
        assert!(err.to_string().contains("newer Sky"), "{err}");
        assert!(fx.calls().is_empty());
        assert_eq!(
            reset(&opened.store, &fx).unwrap_err().code(),
            "settingFailed"
        );
        assert!(fx.calls().is_empty());
    }

    #[test]
    fn reset_restores_values_and_effects() {
        let (s, fx) = (store(), Fake::new());
        update(
            &s,
            &fx,
            patch(serde_json::json!({
                "theme": "dark", "hotkey": "Alt+Space", "autostart": true, "alwaysOnTop": false
            })),
        )
        .unwrap();
        let out = reset(&s, &fx).unwrap();
        assert_eq!(out, AppSettings::default());
        assert_eq!(
            fx.calls()[3..],
            [
                format!("hotkey {DEFAULT_HOTKEY}"),
                "autostart false".into(),
                "top true".into()
            ]
        );
        assert_eq!(fx.active_hotkey(), DEFAULT_HOTKEY);
    }

    #[test]
    fn reset_keeps_first_run_completed() {
        let (s, fx) = (store(), Fake::new());
        update(
            &s,
            &fx,
            patch(serde_json::json!({"theme": "dark", "firstRunCompleted": true})),
        )
        .unwrap();
        let out = reset(&s, &fx).unwrap();
        assert!(out.first_run_completed);
        assert_eq!(out.theme, sky_store::Theme::System);
    }

    #[test]
    fn reset_with_an_unregisterable_default_still_resets_the_rest() {
        let (s, mut fx) = (store(), Fake::new());
        update(
            &s,
            &fx,
            patch(serde_json::json!({
                "theme": "dark", "hotkey": "Alt+Space", "alwaysOnTop": false
            })),
        )
        .unwrap();
        fx.taken_hotkeys = vec![DEFAULT_HOTKEY];
        let out = reset(&s, &fx).unwrap();
        assert_eq!(out, AppSettings::default());
        assert_eq!(s.settings().unwrap(), AppSettings::default());
        assert!(!fx.shortcut_registered());
        assert_eq!(fx.active_hotkey(), DEFAULT_HOTKEY);
        assert!(fx.calls().contains(&format!("drop {DEFAULT_HOTKEY}")));
        assert!(fx.calls().contains(&"top true".to_owned()));
        let warnings = fx.warnings.lock().unwrap();
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("already taken"), "{warnings:?}");
    }

    #[test]
    fn a_failed_reset_for_another_reason_changes_nothing() {
        let (s, mut fx) = (store(), Fake::new());
        update(
            &s,
            &fx,
            patch(serde_json::json!({"theme": "dark", "autostart": true})),
        )
        .unwrap();
        fx.fail_on_top = true;
        update(
            &s,
            &Fake::new(),
            patch(serde_json::json!({"alwaysOnTop": false})),
        )
        .unwrap();
        let err = reset(&s, &fx).unwrap_err();
        assert_eq!(err.code(), "settingFailed");
        assert_eq!(s.settings().unwrap().theme, sky_store::Theme::Dark);
        assert!(fx.warnings.lock().unwrap().is_empty());
    }

    #[test]
    fn an_unchanged_hotkey_is_registered_again_when_it_is_not_registered() {
        let (s, fx) = (store(), Fake::new());
        fx.unregistered
            .store(true, std::sync::atomic::Ordering::Relaxed);
        update(
            &s,
            &fx,
            patch(serde_json::json!({"hotkey": DEFAULT_HOTKEY})),
        )
        .unwrap();
        assert_eq!(fx.calls(), [format!("hotkey {DEFAULT_HOTKEY}")]);
        assert!(fx.shortcut_registered());
    }

    #[test]
    fn rolling_back_a_hotkey_that_was_unregistered_leaves_it_unregistered() {
        let (s, mut fx) = (store(), Fake::new());
        fx.unregistered
            .store(true, std::sync::atomic::Ordering::Relaxed);
        fx.fail_autostart = true;
        let err = update(
            &s,
            &fx,
            patch(serde_json::json!({"hotkey": "Alt+Space", "autostart": true})),
        )
        .unwrap_err();
        assert_eq!(err.code(), "settingFailed");
        assert!(!fx.shortcut_registered());
        assert_eq!(fx.active_hotkey(), DEFAULT_HOTKEY);
    }

    #[test]
    fn accelerators_need_a_real_modifier_unless_they_are_function_keys() {
        for ok in [
            DEFAULT_HOTKEY,
            "Alt+Space",
            "Ctrl+Shift+K",
            "F1",
            "F12",
            "F24",
            "Shift+F5",
            "Super+A",
            "CommandOrControl+Alt+1",
        ] {
            assert!(check_accelerator(ok).is_ok(), "{ok}");
        }
        for bad in [
            "A",
            "Space",
            "Shift+A",
            "Shift+Space",
            "1",
            "",
            "Ctrl+",
            "Nonsense",
        ] {
            assert!(check_accelerator(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn store_errors_map_to_the_documented_codes() {
        assert_eq!(
            store_error(StoreError::Invalid("x".into())).code(),
            "invalidSetting"
        );
        assert_eq!(
            store_error(StoreError::ReadOnly("x".into())).code(),
            "settingFailed"
        );
        assert_eq!(
            store_error(StoreError::Database("x".into())).code(),
            "settingFailed"
        );
    }

    #[test]
    fn real_accelerator_parser_accepts_the_default_and_rejects_nonsense() {
        for ok in [
            DEFAULT_HOTKEY,
            "Alt+Space",
            "Ctrl+Shift+K",
            "F12",
            "CommandOrControl+Alt+1",
        ] {
            assert!(Shortcut::from_str(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "Ctrl+",
            "Nonsense",
            "Ctrl+Shift",
            "Ctrl+Shift+Space+Space+Q",
            "+++",
        ] {
            assert!(Shortcut::from_str(bad).is_err(), "{bad}");
        }
    }
}
