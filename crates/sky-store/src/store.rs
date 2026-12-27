use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{params, Connection};
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::db::{self, now_secs};
use crate::settings::{AppSettings, SettingsPatch};
use crate::StoreError;

const KEY_THEME: &str = "theme";
const KEY_LANGUAGE: &str = "language";
const KEY_HOTKEY: &str = "hotkey";
const KEY_AUTOSTART: &str = "autostart";
const KEY_ALWAYS_ON_TOP: &str = "alwaysOnTop";
const KEY_DEFAULT_CHAT_MODEL: &str = "defaultChatModel";
const KEY_FIRST_RUN_COMPLETED: &str = "firstRunCompleted";
const KEY_SYSTEM_PROMPT: &str = "systemPrompt";
const KEY_AUTO_COMPRESS: &str = "autoCompress";
const KEY_RESOURCES: &str = "resources";
const KEY_VOICE: &str = "voice";
const KEY_TOOLS: &str = "tools";

/// Keys restored by [`Store::reset`]. `firstRunCompleted` is deliberately
/// absent.
const RESET_KEYS: [&str; 11] = [
    KEY_THEME,
    KEY_LANGUAGE,
    KEY_HOTKEY,
    KEY_AUTOSTART,
    KEY_ALWAYS_ON_TOP,
    KEY_DEFAULT_CHAT_MODEL,
    KEY_SYSTEM_PROMPT,
    KEY_AUTO_COMPRESS,
    KEY_RESOURCES,
    KEY_VOICE,
    KEY_TOOLS,
];

/// A store plus the problems met while opening it.
pub struct Opened {
    pub store: Store,
    /// Human-readable problems worth showing to the user: recovered or
    /// read-only databases and stored values that had to be replaced by
    /// defaults.
    pub warnings: Vec<String>,
}

/// The settings and conversation database. Cheap to share behind a reference; every call locks
/// the single connection briefly.
pub struct Store {
    conn: Mutex<Connection>,
    read_only: Option<String>,
    /// Set for the in-memory fallback database: conversation writes are
    /// refused (`storeReadOnly`) instead of going to RAM.
    history_unavailable: Option<String>,
}

impl Store {
    /// Opens (creating and migrating if needed) the database at `path`.
    /// Never fails; see the crate docs for the fallbacks.
    pub fn open(path: &Path) -> Opened {
        let opened = db::open(path);
        let mut opened_store = Self::finish(opened.conn, opened.read_only, opened.warnings);
        opened_store.store.history_unavailable = opened.history_unavailable;
        opened_store
    }

    /// A private in-memory store. Nothing is persisted.
    pub fn open_in_memory() -> Opened {
        let conn = db::open_memory().expect("an in-memory SQLite database can always be created");
        Self::finish(conn, None, Vec::new())
    }

    fn finish(conn: Connection, read_only: Option<String>, mut warnings: Vec<String>) -> Opened {
        let store = Self {
            conn: Mutex::new(conn),
            read_only,
            history_unavailable: None,
        };
        match store.load() {
            Ok((_, w)) => warnings.extend(w),
            Err(e) => warnings.push(format!("Stored settings could not be read: {e}")),
        }
        // A reply that was still streaming when Sky last ended can never
        // finish. A read-only session cannot mark it; reads report it as
        // interrupted instead.
        if store.read_only.is_none() {
            if let Err(e) = store.recover_interrupted() {
                warnings.push(format!("Interrupted replies could not be marked: {e}"));
            }
        }
        Opened { store, warnings }
    }

    /// Why writes are blocked, if they are.
    pub fn read_only_reason(&self) -> Option<&str> {
        self.read_only.as_deref()
    }

    /// Why conversation history cannot be saved this session, if it cannot:
    /// the database is read-only, or Sky fell back to an in-memory database
    /// (settings then still change for the session; history does not).
    pub fn history_unavailable_reason(&self) -> Option<&str> {
        self.read_only
            .as_deref()
            .or(self.history_unavailable.as_deref())
    }

    pub(crate) fn conn(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn writable(&self) -> Result<(), StoreError> {
        match &self.read_only {
            Some(reason) => Err(StoreError::ReadOnly(reason.clone())),
            None => Ok(()),
        }
    }

    /// Current settings. A stored value that does not parse falls back to its
    /// default on its own; the other keys are unaffected.
    pub fn settings(&self) -> Result<AppSettings, StoreError> {
        self.load().map(|(settings, _)| settings)
    }

    /// Like [`Store::settings`], with a warning per replaced value.
    pub fn load(&self) -> Result<(AppSettings, Vec<String>), StoreError> {
        let rows = read_rows(&self.conn())?;
        Ok(settings_from_rows(&rows))
    }

    /// Validates and stores `patch` in one transaction and returns the
    /// resulting settings. Nothing changes if any part fails.
    ///
    /// The result is the settings read before the write with the patch
    /// applied, so a failed re-read after the commit cannot turn a stored
    /// change into an error.
    pub fn update(&self, patch: SettingsPatch) -> Result<AppSettings, StoreError> {
        let patch = patch.validated()?;
        self.writable()?;
        let mut conn = self.conn();
        let (mut result, _) = settings_from_rows(&read_rows(&conn)?);
        let tx = conn.transaction()?;
        let now = now_secs();
        if let Some(v) = patch.theme {
            put(&tx, KEY_THEME, &v, now)?;
        }
        if let Some(v) = patch.language {
            put(&tx, KEY_LANGUAGE, &v, now)?;
        }
        if let Some(v) = &patch.hotkey {
            put(&tx, KEY_HOTKEY, v, now)?;
        }
        if let Some(v) = patch.autostart {
            put(&tx, KEY_AUTOSTART, &v, now)?;
        }
        if let Some(v) = patch.always_on_top {
            put(&tx, KEY_ALWAYS_ON_TOP, &v, now)?;
        }
        match &patch.default_chat_model {
            Some(Some(model)) => put(&tx, KEY_DEFAULT_CHAT_MODEL, model, now)?,
            Some(None) => remove(&tx, KEY_DEFAULT_CHAT_MODEL)?,
            None => {}
        }
        if let Some(v) = patch.first_run_completed {
            put(&tx, KEY_FIRST_RUN_COMPLETED, &v, now)?;
        }
        if let Some(v) = &patch.system_prompt {
            put(&tx, KEY_SYSTEM_PROMPT, v, now)?;
        }
        if let Some(v) = patch.auto_compress {
            put(&tx, KEY_AUTO_COMPRESS, &v, now)?;
        }
        if let Some(v) = &patch.resources {
            put(&tx, KEY_RESOURCES, v, now)?;
        }
        if let Some(v) = &patch.voice {
            put(&tx, KEY_VOICE, v, now)?;
        }
        if let Some(v) = &patch.tools {
            put(&tx, KEY_TOOLS, v, now)?;
        }
        tx.commit()?;
        patch.apply_to(&mut result);
        Ok(result)
    }

    /// Restores theme, language, hotkey, autostart, always-on-top, the default chat
    /// model, the system prompt and auto-compression to their defaults. `firstRunCompleted` is kept so a reset does
    /// not bring the welcome screen back. Keys this build does not know are
    /// kept too.
    pub fn reset(&self) -> Result<AppSettings, StoreError> {
        self.writable()?;
        let mut conn = self.conn();
        let (mut result, _) = settings_from_rows(&read_rows(&conn)?);
        let tx = conn.transaction()?;
        for key in RESET_KEYS {
            remove(&tx, key)?;
        }
        tx.commit()?;
        let defaults = AppSettings::default();
        result.theme = defaults.theme;
        result.language = defaults.language;
        result.hotkey = defaults.hotkey;
        result.autostart = defaults.autostart;
        result.always_on_top = defaults.always_on_top;
        result.default_chat_model = defaults.default_chat_model;
        result.system_prompt = defaults.system_prompt;
        result.auto_compress = defaults.auto_compress;
        result.resources = defaults.resources;
        result.voice = defaults.voice;
        result.tools = defaults.tools;
        Ok(result)
    }

    #[cfg(test)]
    pub(crate) fn with_conn<T>(&self, f: impl FnOnce(&Connection) -> T) -> T {
        f(&self.conn())
    }
}

fn settings_from_rows(rows: &HashMap<String, String>) -> (AppSettings, Vec<String>) {
    let mut warnings = Vec::new();
    let mut s = AppSettings::default();
    read_key(rows, KEY_THEME, &mut s.theme, &mut warnings);
    read_key(rows, KEY_LANGUAGE, &mut s.language, &mut warnings);
    read_key(rows, KEY_HOTKEY, &mut s.hotkey, &mut warnings);
    if s.hotkey.trim().is_empty() {
        s.hotkey = AppSettings::default().hotkey;
        warnings.push(format!(
            "Stored setting {KEY_HOTKEY} is empty; using the default."
        ));
    }
    read_key(rows, KEY_AUTOSTART, &mut s.autostart, &mut warnings);
    read_key(rows, KEY_ALWAYS_ON_TOP, &mut s.always_on_top, &mut warnings);
    read_key(
        rows,
        KEY_DEFAULT_CHAT_MODEL,
        &mut s.default_chat_model,
        &mut warnings,
    );
    read_key(
        rows,
        KEY_FIRST_RUN_COMPLETED,
        &mut s.first_run_completed,
        &mut warnings,
    );
    read_key(rows, KEY_SYSTEM_PROMPT, &mut s.system_prompt, &mut warnings);
    read_key(rows, KEY_AUTO_COMPRESS, &mut s.auto_compress, &mut warnings);
    read_key(rows, KEY_RESOURCES, &mut s.resources, &mut warnings);
    read_key(rows, KEY_VOICE, &mut s.voice, &mut warnings);
    read_key(rows, KEY_TOOLS, &mut s.tools, &mut warnings);
    (s, warnings)
}

fn read_rows(conn: &Connection) -> Result<HashMap<String, String>, StoreError> {
    let mut stmt = conn.prepare("SELECT key, value FROM settings")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn read_key<T: DeserializeOwned>(
    rows: &HashMap<String, String>,
    key: &str,
    out: &mut T,
    warnings: &mut Vec<String>,
) {
    let Some(raw) = rows.get(key) else { return };
    match serde_json::from_str::<T>(raw) {
        Ok(value) => *out = value,
        Err(e) => warnings.push(format!(
            "Stored setting {key} is invalid ({e}); using the default."
        )),
    }
}

fn put<T: Serialize>(
    tx: &rusqlite::Transaction<'_>,
    key: &str,
    value: &T,
    now: i64,
) -> Result<(), StoreError> {
    let json = serde_json::to_string(value)
        .map_err(|e| StoreError::Database(format!("encoding {key}: {e}")))?;
    tx.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        params![key, json, now],
    )?;
    Ok(())
}

fn remove(tx: &rusqlite::Transaction<'_>, key: &str) -> Result<(), StoreError> {
    tx.execute("DELETE FROM settings WHERE key = ?1", params![key])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{
        Language, ModelRef, ResourceProfile, ResourceSettings, Theme, DEFAULT_HOTKEY,
    };
    use crate::SCHEMA_VERSION;
    use rusqlite::Connection;
    use serde_json::json;

    fn patch(v: serde_json::Value) -> SettingsPatch {
        serde_json::from_value(v).unwrap()
    }

    fn mem() -> Store {
        let opened = Store::open_in_memory();
        assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
        opened.store
    }

    fn raw_set(path: &Path, key: &str, value: &str) {
        let c = Connection::open(path).unwrap();
        c.execute(
            "INSERT OR REPLACE INTO settings (key, value, updated_at) VALUES (?1, ?2, 0)",
            params![key, value],
        )
        .unwrap();
    }

    fn invalid_files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(".invalid-"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn fresh_store_returns_defaults() {
        assert_eq!(mem().settings().unwrap(), AppSettings::default());
    }

    #[test]
    fn patch_round_trip_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        let model = ModelRef {
            provider_id: "ollama".into(),
            model_id: "llama3:8b".into(),
        };
        {
            let opened = Store::open(&path);
            assert!(opened.warnings.is_empty());
            let updated = opened
                .store
                .update(patch(json!({
                    "theme": "dark",
                    "hotkey": "Alt+Space",
                    "autostart": true,
                    "alwaysOnTop": false,
                    "defaultChatModel": {"providerId": "ollama", "modelId": "llama3:8b"},
                    "firstRunCompleted": true,
                    "systemPrompt": "  Be brief. ",
                    "autoCompress": false,
                })))
                .unwrap();
            assert_eq!(updated.theme, Theme::Dark);
            assert_eq!(updated.default_chat_model.as_ref(), Some(&model));
        }
        let opened = Store::open(&path);
        assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
        let s = opened.store.settings().unwrap();
        assert_eq!(
            s,
            AppSettings {
                theme: Theme::Dark,
                language: Language::System,
                hotkey: "Alt+Space".into(),
                autostart: true,
                always_on_top: false,
                default_chat_model: Some(model),
                first_run_completed: true,
                system_prompt: "Be brief.".into(),
                auto_compress: false,
                resources: ResourceSettings::default(),
                voice: crate::settings::VoiceSettings::default(),
                tools: crate::settings::ToolSettings::default(),
            }
        );
    }

    #[test]
    fn partial_patch_leaves_other_values_and_null_clears_the_model() {
        let store = mem();
        store
            .update(patch(json!({
                "theme": "light",
                "defaultChatModel": {"providerId": "p", "modelId": "m"},
            })))
            .unwrap();
        let s = store.update(patch(json!({"autostart": true}))).unwrap();
        assert_eq!(s.theme, Theme::Light);
        assert!(s.default_chat_model.is_some());
        let s = store
            .update(patch(json!({"defaultChatModel": null})))
            .unwrap();
        assert_eq!(s.default_chat_model, None);
        assert_eq!(s.theme, Theme::Light);
        assert_eq!(store.update(SettingsPatch::default()).unwrap(), s);
    }

    #[test]
    fn invalid_patch_changes_nothing() {
        let store = mem();
        store.update(patch(json!({"theme": "dark"}))).unwrap();
        let err = store
            .update(patch(json!({"theme": "light", "hotkey": "  "})))
            .unwrap_err();
        assert!(matches!(err, StoreError::Invalid(_)));
        assert_eq!(store.settings().unwrap().theme, Theme::Dark);
    }

    #[test]
    fn hotkey_is_stored_trimmed() {
        let store = mem();
        let s = store.update(patch(json!({"hotkey": " Ctrl+K "}))).unwrap();
        assert_eq!(s.hotkey, "Ctrl+K");
    }

    #[test]
    fn reset_restores_defaults_but_keeps_unknown_keys_and_first_run() {
        let store = mem();
        store
            .update(patch(json!({
                "theme": "dark", "autostart": true, "alwaysOnTop": false,
                "hotkey": "Ctrl+K", "firstRunCompleted": true,
                "systemPrompt": "Answer in French.",
                "defaultChatModel": {"providerId": "ollama", "modelId": "m"}
            })))
            .unwrap();
        store.with_conn(|c| {
            c.execute(
                "INSERT INTO settings (key, value, updated_at) VALUES ('futureKey', '{\"a\":1}', 0)",
                [],
            )
            .unwrap();
        });
        let expected = AppSettings {
            first_run_completed: true,
            ..AppSettings::default()
        };
        assert_eq!(store.reset().unwrap(), expected);
        assert_eq!(store.settings().unwrap(), expected);
        let kept: String = store.with_conn(|c| {
            c.query_row(
                "SELECT value FROM settings WHERE key='futureKey'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        });
        assert_eq!(kept, "{\"a\":1}");
    }

    #[test]
    fn unknown_keys_survive_updates() {
        let store = mem();
        store.with_conn(|c| {
            c.execute("INSERT INTO settings VALUES ('futureKey', '1', 0)", [])
                .unwrap();
        });
        store.update(patch(json!({"theme": "dark"}))).unwrap();
        let n: i64 = store.with_conn(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM settings WHERE key='futureKey'",
                [],
                |r| r.get(0),
            )
            .unwrap()
        });
        assert_eq!(n, 1);
    }

    #[test]
    fn invalid_stored_values_fall_back_per_key_with_warnings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        {
            let opened = Store::open(&path);
            opened
                .store
                .update(patch(json!({"autostart": true, "alwaysOnTop": false})))
                .unwrap();
        }
        raw_set(&path, "theme", "\"purple\"");
        raw_set(&path, "language", "\"klingon\"");
        raw_set(&path, "hotkey", "42");
        raw_set(&path, "defaultChatModel", "{\"providerId\":1}");
        raw_set(&path, "firstRunCompleted", "not json");
        let opened = Store::open(&path);
        let s = opened.store.settings().unwrap();
        assert_eq!(s.theme, Theme::System);
        assert_eq!(s.language, Language::System);
        assert_eq!(s.hotkey, DEFAULT_HOTKEY);
        assert_eq!(s.default_chat_model, None);
        assert!(!s.first_run_completed);
        // Valid keys are untouched.
        assert!(s.autostart);
        assert!(!s.always_on_top);
        assert_eq!(opened.warnings.len(), 5, "{:?}", opened.warnings);
        for key in [
            "theme",
            "language",
            "hotkey",
            "defaultChatModel",
            "firstRunCompleted",
        ] {
            assert!(opened.warnings.iter().any(|w| w.contains(key)), "{key}");
        }
        // The bad rows are repaired by the next write of that key.
        let fixed = opened
            .store
            .update(patch(json!({"theme": "light"})))
            .unwrap();
        assert_eq!(fixed.theme, Theme::Light);
    }

    #[test]
    fn empty_stored_hotkey_falls_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        drop(Store::open(&path));
        raw_set(&path, "hotkey", "\"  \"");
        let opened = Store::open(&path);
        assert_eq!(opened.store.settings().unwrap().hotkey, DEFAULT_HOTKEY);
        assert_eq!(opened.warnings.len(), 1);
    }

    #[test]
    fn corrupt_file_is_moved_aside_and_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        std::fs::write(
            &path,
            b"this is definitely not a sqlite database, just text",
        )
        .unwrap();
        let opened = Store::open(&path);
        assert_eq!(opened.warnings.len(), 1, "{:?}", opened.warnings);
        assert!(opened.warnings[0].contains("moved to"));
        let moved = invalid_files(dir.path());
        assert_eq!(moved.len(), 1, "{moved:?}");
        assert!(moved[0].starts_with("sky.db.invalid-"));
        assert_eq!(
            std::fs::read(dir.path().join(&moved[0])).unwrap(),
            b"this is definitely not a sqlite database, just text"
        );
        assert!(opened.store.read_only_reason().is_none());
        assert_eq!(opened.store.settings().unwrap(), AppSettings::default());
        opened
            .store
            .update(patch(json!({"theme": "dark"})))
            .unwrap();
        drop(opened);
        let again = Store::open(&path);
        assert!(again.warnings.is_empty());
        assert_eq!(again.store.settings().unwrap().theme, Theme::Dark);
    }

    #[test]
    fn database_with_damaged_pages_is_recovered() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        {
            let opened = Store::open(&path);
            for i in 0..50 {
                opened.store.with_conn(|c| {
                    c.execute(
                        "INSERT INTO settings VALUES (?1, ?2, 0)",
                        params![format!("filler{i}"), "x".repeat(500)],
                    )
                    .unwrap();
                });
            }
        }
        // Zero out the middle of the file: header stays valid, content does not.
        let mut bytes = std::fs::read(&path).unwrap();
        assert!(bytes.len() > 8192);
        for b in &mut bytes[4096..8192] {
            *b = 0xFF;
        }
        std::fs::write(&path, bytes).unwrap();
        let opened = Store::open(&path);
        assert_eq!(invalid_files(dir.path()).len(), 1);
        assert_eq!(opened.warnings.len(), 1, "{:?}", opened.warnings);
        assert_eq!(opened.store.settings().unwrap(), AppSettings::default());
    }

    #[test]
    fn newer_schema_is_read_only_and_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        {
            let opened = Store::open(&path);
            opened
                .store
                .update(patch(json!({"theme": "dark"})))
                .unwrap();
        }
        {
            let c = Connection::open(&path).unwrap();
            c.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
                .unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        let opened = Store::open(&path);
        assert_eq!(opened.warnings.len(), 1, "{:?}", opened.warnings);
        assert!(opened.warnings[0].contains("newer Sky"));
        assert!(opened.store.read_only_reason().is_some());
        // Reads still work.
        assert_eq!(opened.store.settings().unwrap().theme, Theme::Dark);
        // Writes are refused with a clear error.
        let err = opened
            .store
            .update(patch(json!({"theme": "light"})))
            .unwrap_err();
        assert!(matches!(err, StoreError::ReadOnly(_)), "{err}");
        assert!(err.to_string().contains("newer Sky"));
        assert!(matches!(opened.store.reset(), Err(StoreError::ReadOnly(_))));
        drop(opened);
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "file must be untouched"
        );
        assert!(invalid_files(dir.path()).is_empty());
    }

    #[test]
    fn older_schema_is_migrated_forward() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sky.db");
        {
            let c = Connection::open(&path).unwrap();
            // Version 0 with an unrelated table: a database Sky has not touched yet.
            c.execute_batch("CREATE TABLE unrelated (x)").unwrap();
        }
        let opened = Store::open(&path);
        assert!(opened.warnings.is_empty(), "{:?}", opened.warnings);
        let v: u32 = opened.store.with_conn(|c| {
            c.query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap()
        });
        assert_eq!(v, SCHEMA_VERSION);
    }

    #[test]
    fn unopenable_location_falls_back_to_memory_with_a_warning() {
        let dir = tempfile::tempdir().unwrap();
        // A directory where the file should be: cannot be opened as a database
        // and cannot be... moved aside onto itself, so memory is the last resort.
        let blocker = dir.path().join("file");
        std::fs::write(&blocker, b"x").unwrap();
        let path = blocker.join("nested").join("sky.db");
        let opened = Store::open(&path);
        assert_eq!(opened.warnings.len(), 1, "{:?}", opened.warnings);
        assert!(opened.warnings[0].contains("cannot be saved"));
        let s = opened
            .store
            .update(patch(json!({"theme": "dark"})))
            .unwrap();
        assert_eq!(s.theme, Theme::Dark);
    }

    #[test]
    fn serialized_settings_use_camel_case() {
        let v = serde_json::to_value(mem().settings().unwrap()).unwrap();
        assert!(v.get("alwaysOnTop").is_some());
        assert!(v.get("firstRunCompleted").is_some());
        assert!(v.get("defaultChatModel").is_some());
        assert_eq!(v["systemPrompt"], "");
        assert_eq!(v["autoCompress"], true);
    }

    #[test]
    fn resources_default_persist_validate_and_reset() {
        let store = mem();
        assert_eq!(
            store.settings().unwrap().resources,
            ResourceSettings::default()
        );
        let saved = store
            .update(patch(
                json!({"resources": {"profile": "custom", "ramBudgetMib": 4096,
                "vramBudgetMib": null, "idleUnloadSecs": 0}}),
            ))
            .unwrap()
            .resources;
        assert_eq!(saved.profile, ResourceProfile::Custom);
        assert_eq!(saved.ram_budget_mib, Some(4096));
        assert_eq!(store.settings().unwrap().resources, saved, "persisted");
        assert!(store
            .update(patch(
                json!({"resources": {"profile": "eco", "ramBudgetMib": 1}})
            ))
            .is_err());
        assert!(serde_json::from_value::<SettingsPatch>(
            json!({"resources": {"profile": "turbo"}})
        )
        .is_err());
        assert_eq!(
            store.reset().unwrap().resources,
            ResourceSettings::default()
        );
    }

    #[test]
    fn voice_is_off_by_default_persists_and_reset_switches_it_off() {
        let store = mem();
        let d = store.settings().unwrap().voice;
        assert!(!d.enabled && !d.auto_send);
        let saved = store
            .update(patch(
                json!({"voice": {"enabled": true, "pttHotkey": "Alt+V",
                "autoSend": true, "language": "en"}}),
            ))
            .unwrap()
            .voice;
        assert!(saved.enabled && saved.auto_send);
        assert_eq!(store.settings().unwrap().voice, saved, "persisted");
        assert!(store
            .update(patch(json!({"voice": {"enabled": true, "pttHotkey": "",
                "autoSend": false, "language": "auto"}})))
            .is_err());
        assert_eq!(
            store.settings().unwrap().voice,
            saved,
            "failed update changes nothing"
        );
        assert_eq!(store.reset().unwrap().voice, d);
        assert_eq!(store.settings().unwrap().voice, d);
    }

    #[test]
    fn tools_are_off_by_default_persist_and_reset_switches_them_off() {
        let store = mem();
        assert!(!store.settings().unwrap().tools.enabled);
        store
            .update(patch(json!({"tools": {"enabled": true}})))
            .unwrap();
        assert!(store.settings().unwrap().tools.enabled, "persisted");
        assert!(!store.reset().unwrap().tools.enabled);
        assert!(!store.settings().unwrap().tools.enabled);
    }

    #[test]
    fn auto_compress_defaults_to_true_persists_and_reset_restores_it() {
        let store = mem();
        assert!(store.settings().unwrap().auto_compress);
        assert!(
            !store
                .update(patch(json!({"autoCompress": false})))
                .unwrap()
                .auto_compress
        );
        assert!(!store.settings().unwrap().auto_compress);
        assert!(store.reset().unwrap().auto_compress);
        assert!(store.settings().unwrap().auto_compress);
    }

    #[test]
    fn oversized_system_prompt_is_rejected_and_changes_nothing() {
        let store = mem();
        store
            .update(patch(json!({"systemPrompt": "keep me"})))
            .unwrap();
        let err = store
            .update(patch(
                json!({"theme": "dark", "systemPrompt": "x".repeat(8001)}),
            ))
            .unwrap_err();
        assert!(matches!(err, StoreError::Invalid(_)), "{err}");
        let s = store.settings().unwrap();
        assert_eq!(s.system_prompt, "keep me");
        assert_eq!(s.theme, Theme::System);
        // An empty string clears it; a reset does too.
        assert_eq!(
            store
                .update(patch(json!({"systemPrompt": "  "})))
                .unwrap()
                .system_prompt,
            ""
        );
        store
            .update(patch(json!({"systemPrompt": "again"})))
            .unwrap();
        assert_eq!(store.reset().unwrap().system_prompt, "");
        assert_eq!(store.settings().unwrap().system_prompt, "");
    }

    #[test]
    fn language_round_trips_and_resets() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("sky.db")).store;
        assert_eq!(store.settings().unwrap().language, Language::System);
        let out = store.update(patch(json!({"language": "de"}))).unwrap();
        assert_eq!(out.language, Language::De);
        assert_eq!(store.settings().unwrap().language, Language::De);
        // Only the listed languages exist: anything else is refused when the patch is read.
        assert!(serde_json::from_value::<SettingsPatch>(json!({"language": "fr"})).is_err());
        assert_eq!(store.settings().unwrap().language, Language::De);
        assert_eq!(store.reset().unwrap().language, Language::System);
        assert_eq!(store.settings().unwrap().language, Language::System);
    }
}
