use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use std::path::{Path, PathBuf};

use futures_util::future::{AbortHandle, AbortRegistration};
use sky_agent::Steer;
use sky_agent::ToolSet;
use sky_automation::KillSwitch;
use sky_permissions::{Broker, Config as PermissionConfig};
use sky_providers::ProviderError;
use sky_store::{Store, DEFAULT_HOTKEY};
use tauri::ipc::Channel;

use crate::permissions::PromptEvent;

use crate::providers::ProviderManager;
use crate::secrets::{KeyringStore, SecretStore};

/// Environment variable overriding the built-in Ollama endpoint.
pub const OLLAMA_URL_ENV: &str = "SKY_OLLAMA_URL";

/// Messages that may wait to join one running chat.
const MAX_STEERING: usize = 8;
/// Upper bound on simultaneously running chats.
pub const MAX_CONCURRENT_CHATS: usize = 16;
/// Upper bound on simultaneously running model downloads.
pub const MAX_CONCURRENT_PULLS: usize = 2;
/// File name of the settings database in the app data directory.
pub const DATABASE_FILE: &str = "sky.db";
const MAX_REQUEST_ID_LEN: usize = 64;

/// A running chat: its abort handle plus a token that tells it apart from a
/// later chat that reuses the same request id.
struct ActiveChat {
    token: u64,
    handle: AbortHandle,
    /// Messages that join it with the next request; `None` while it takes none.
    steering: Option<Vec<Steer>>,
}

/// A running model download. At most one runs per provider and model.
struct ActivePull {
    token: u64,
    handle: AbortHandle,
    provider_id: String,
    model: String,
}

pub struct AppState {
    pub providers: ProviderManager,
    pub store: Arc<Store>,
    /// Where `sky.db` lives, if on disk. Deleting all history also cleans
    /// the database copies kept there (R-15).
    pub data_dir: Option<PathBuf>,
    /// Sky's own folders; tools and connected servers must stay out.
    pub own_data: Vec<PathBuf>,
    /// Decides every action that needs the user's permission. Decisions and
    /// the audit log are stored in `store`.
    pub permissions: Arc<Broker>,
    /// What a chat with tools may offer the model (ADR 0014).
    pub tools: ToolSet,
    /// Stops what the broker cannot: running desktop automation (which lets
    /// go of held keys) and the microphone. Triggered together with the
    /// broker's emergency stop, by a panic and before Sky exits.
    pub stop: KillSwitch,
    /// Tokens per provider that could not be saved (the database is read
    /// only). They still count towards the monthly limit in this session.
    unsaved_usage: Mutex<HashMap<String, u64>>,
    /// Where permission questions are sent: the main window's channel, once
    /// it has subscribed.
    prompt_channel: Mutex<Option<Channel<PromptEvent>>>,
    /// Running chat requests by client-chosen id, so the UI can stop them.
    active_chats: Mutex<HashMap<String, ActiveChat>>,
    /// Running model downloads by client-chosen id.
    active_pulls: Mutex<HashMap<String, ActivePull>>,
    next_token: AtomicU64,
    /// Problems found at startup that the UI should show the user.
    warnings: Mutex<Vec<String>>,
    /// Serialises settings changes: side effects and the database write must
    /// not interleave between two updates.
    settings_lock: Mutex<()>,
    /// The accelerator the global shortcut is (or was last tried to be)
    /// registered with. It can differ from the stored setting when the
    /// stored one could not be registered at startup.
    active_hotkey: Mutex<String>,
    shortcut_registered: AtomicBool,
    /// Whether the tray icon exists. Without it, closing the window must
    /// quit the app, otherwise Sky would be running with no way to reach it.
    tray_available: AtomicBool,
}

impl AppState {
    /// Builds the state from the process environment, the user's provider
    /// configuration in `config_dir`, the settings database in `data_dir`
    /// and the OS credential store.
    pub fn from_env(config_dir: Option<&Path>, data_dir: Option<&Path>) -> Self {
        let configured = std::env::var(OLLAMA_URL_ENV).ok();
        Self::new(
            configured.as_deref(),
            config_dir,
            data_dir,
            Arc::new(KeyringStore),
        )
    }

    /// Problems with the configuration are not fatal: they are reported on
    /// stderr and as warnings for the UI.
    pub fn new(
        ollama_url: Option<&str>,
        config_dir: Option<&Path>,
        data_dir: Option<&Path>,
        secrets: Arc<dyn SecretStore>,
    ) -> Self {
        let (providers, mut warnings) = ProviderManager::load(ollama_url, config_dir, secrets);
        let opened = match data_dir {
            Some(dir) => Store::open(&dir.join(DATABASE_FILE)),
            // Without a data directory settings live in memory only; the
            // caller reports why.
            None => Store::open_in_memory(),
        };
        for w in &opened.warnings {
            tracing::warn!("{w}");
        }
        warnings.extend(opened.warnings);
        let active_hotkey = opened
            .store
            .settings()
            .map_or_else(|_| DEFAULT_HOTKEY.to_owned(), |s| s.hotkey);
        let store = Arc::new(opened.store);
        let (permissions, permission_warnings) =
            Broker::new(store.clone(), store.clone(), PermissionConfig::default());
        for w in &permission_warnings {
            eprintln!("sky: {w}");
        }
        warnings.extend(permission_warnings);
        let own_data: Vec<PathBuf> = [config_dir, data_dir]
            .into_iter()
            .flatten()
            .map(Path::to_path_buf)
            .collect();
        let tools = sky_agent::builtin::tools(dirs::home_dir().as_deref(), &own_data)
            .unwrap_or_else(|e| {
                warnings.push(format!("Tools are not available: {e}"));
                ToolSet::new()
            });
        Self {
            providers,
            store,
            data_dir: data_dir.map(Path::to_path_buf),
            own_data,
            permissions: Arc::new(permissions),
            tools,
            stop: KillSwitch::new(),
            unsaved_usage: Mutex::default(),
            prompt_channel: Mutex::new(None),
            active_chats: Mutex::new(HashMap::new()),
            active_pulls: Mutex::new(HashMap::new()),
            next_token: AtomicU64::new(0),
            warnings: Mutex::new(warnings),
            settings_lock: Mutex::new(()),
            active_hotkey: Mutex::new(active_hotkey),
            shortcut_registered: AtomicBool::new(false),
            tray_available: AtomicBool::new(false),
        }
    }

    /// Replaces the channel permission questions are sent to.
    pub fn set_prompt_channel(&self, channel: Channel<PromptEvent>) {
        *self
            .prompt_channel
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(channel);
    }

    /// Sends a permission event to the window. Returns `false` when no
    /// window listens (the caller then withdraws the question).
    pub fn send_prompt_event(&self, event: PromptEvent) -> bool {
        let mut slot = self
            .prompt_channel
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match slot.as_ref().map(|c| c.send(event)) {
            Some(Ok(())) => true,
            Some(Err(_)) => {
                // The window that subscribed is gone.
                *slot = None;
                false
            }
            None => false,
        }
    }

    pub fn warnings(&self) -> Vec<String> {
        self.warnings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Adds a problem for the UI to show (and logs it).
    pub fn add_warning(&self, warning: String) {
        tracing::warn!("{warning}");
        self.warnings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(warning);
    }

    /// Held while a settings change runs its side effects and is saved.
    pub fn lock_settings(&self) -> MutexGuard<'_, ()> {
        self.settings_lock.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn active_hotkey(&self) -> String {
        self.active_hotkey
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set_active_hotkey(&self, accelerator: &str) {
        *self.active_hotkey.lock().unwrap_or_else(|e| e.into_inner()) = accelerator.to_owned();
    }

    pub fn set_shortcut_registered(&self, registered: bool) {
        self.shortcut_registered
            .store(registered, Ordering::Relaxed);
    }

    pub fn shortcut_registered(&self) -> bool {
        self.shortcut_registered.load(Ordering::Relaxed)
    }

    pub fn set_tray_available(&self, available: bool) {
        self.tray_available.store(available, Ordering::Relaxed);
    }

    pub fn tray_available(&self) -> bool {
        self.tray_available.load(Ordering::Relaxed)
    }

    fn chats(&self) -> MutexGuard<'_, HashMap<String, ActiveChat>> {
        self.active_chats.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Registers a running chat under `request_id`. Fails if the id is
    /// malformed, already in use, or [`MAX_CONCURRENT_CHATS`] are running.
    /// The returned guard unregisters the chat when dropped, on every exit
    /// path; the registration is what the chat future must be wrapped in.
    pub fn begin_chat(
        &self,
        request_id: &str,
    ) -> Result<(ChatGuard<'_>, AbortRegistration), ProviderError> {
        validate_request_id(request_id)?;
        let (handle, registration) = AbortHandle::new_pair();
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        let mut chats = self.chats();
        let running = chats.len();
        match chats.entry(request_id.to_owned()) {
            Entry::Occupied(_) => Err(ProviderError::InvalidRequest(format!(
                "request id {request_id:?} is already in use"
            ))),
            Entry::Vacant(_) if running >= MAX_CONCURRENT_CHATS => {
                Err(ProviderError::InvalidRequest(format!(
                    "too many chats running (limit {MAX_CONCURRENT_CHATS})"
                )))
            }
            Entry::Vacant(slot) => {
                slot.insert(ActiveChat {
                    token,
                    handle,
                    steering: None,
                });
                Ok((
                    ChatGuard {
                        state: self,
                        request_id: request_id.to_owned(),
                        token,
                    },
                    registration,
                ))
            }
        }
    }

    /// Aborts one running chat. Returns `false` if it was not running.
    pub fn cancel_chat(&self, request_id: &str) -> bool {
        let chat = self.chats().remove(request_id);
        chat.map(|c| c.handle.abort()).is_some()
    }

    /// Lets messages join the running chat from now on. Only a chat with
    /// tools has a place where they fit in.
    pub fn accept_steering(&self, request_id: &str) {
        if let Some(chat) = self.chats().get_mut(request_id) {
            chat.steering.get_or_insert_default();
        }
    }

    /// Adds a message to a running chat. `false`: it takes none, so it must
    /// wait for the next turn.
    pub fn steer_chat(&self, request_id: &str, steer: Steer) -> bool {
        let mut chats = self.chats();
        let waiting = chats.get_mut(request_id).and_then(|c| c.steering.as_mut());
        match waiting {
            Some(waiting) if waiting.len() < MAX_STEERING => {
                waiting.push(steer);
                true
            }
            _ => false,
        }
    }

    /// The messages that wait to join the chat.
    pub fn take_steering(&self, request_id: &str) -> Vec<Steer> {
        let mut chats = self.chats();
        let waiting = chats.get_mut(request_id).and_then(|c| c.steering.as_mut());
        waiting.map(std::mem::take).unwrap_or_default()
    }

    fn pulls(&self) -> MutexGuard<'_, HashMap<String, ActivePull>> {
        self.active_pulls.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Registers a running model download under `request_id`. Fails if the id
    /// is malformed or in use, the same model is already being pulled from
    /// that provider, or [`MAX_CONCURRENT_PULLS`] are running.
    pub fn begin_pull(
        &self,
        request_id: &str,
        provider_id: &str,
        model: &str,
    ) -> Result<(PullGuard<'_>, AbortRegistration), ProviderError> {
        validate_request_id(request_id)?;
        let (handle, registration) = AbortHandle::new_pair();
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        let mut pulls = self.pulls();
        if pulls.contains_key(request_id) {
            return Err(ProviderError::InvalidRequest(format!(
                "request id {request_id:?} is already in use"
            )));
        }
        if pulls
            .values()
            .any(|p| p.provider_id == provider_id && p.model == model)
        {
            return Err(ProviderError::InvalidRequest(format!(
                "{model} is already being downloaded"
            )));
        }
        if pulls.len() >= MAX_CONCURRENT_PULLS {
            return Err(ProviderError::InvalidRequest(format!(
                "too many downloads running (limit {MAX_CONCURRENT_PULLS})"
            )));
        }
        pulls.insert(
            request_id.to_owned(),
            ActivePull {
                token,
                handle,
                provider_id: provider_id.to_owned(),
                model: model.to_owned(),
            },
        );
        Ok((
            PullGuard {
                state: self,
                request_id: request_id.to_owned(),
                token,
            },
            registration,
        ))
    }

    /// Whether a download of `model` from `provider_id` is running.
    pub fn is_pulling(&self, provider_id: &str, model: &str) -> bool {
        self.pulls()
            .values()
            .any(|p| p.provider_id == provider_id && p.model == model)
    }

    fn unsaved(&self) -> MutexGuard<'_, HashMap<String, u64>> {
        self.unsaved_usage.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn add_unsaved_usage(&self, provider_id: &str, tokens: u64) {
        let mut unsaved = self.unsaved();
        let sum = unsaved.entry(provider_id.to_owned()).or_default();
        *sum = sum.saturating_add(tokens);
    }

    pub fn unsaved_usage(&self, provider_id: &str) -> u64 {
        self.unsaved().get(provider_id).copied().unwrap_or_default()
    }

    pub fn clear_unsaved_usage(&self) {
        self.unsaved().clear();
    }

    /// Aborts one running download. Returns `false` if it was not running.
    pub fn cancel_pull(&self, request_id: &str) -> bool {
        let pull = self.pulls().remove(request_id);
        pull.map(|p| p.handle.abort()).is_some()
    }

    /// Aborts every chat, download, recording and automation run, and lets go
    /// of keys that automation holds. Used by the emergency stop and before
    /// Sky exits or restarts, because the system keeps such keys pressed after
    /// the process is gone.
    pub fn abort_everything(&self) {
        self.stop.trigger("Sky was stopped");
        self.abort_all();
        for (_, pull) in self.pulls().drain() {
            pull.handle.abort();
        }
    }

    /// Aborts every running chat. Returns how many were stopped.
    pub fn abort_all(&self) -> usize {
        let mut chats = self.chats();
        let n = chats.len();
        for (_, chat) in chats.drain() {
            chat.handle.abort();
        }
        n
    }

    #[cfg(test)]
    fn running_chats(&self) -> usize {
        self.chats().len()
    }

    #[cfg(test)]
    fn running_pulls(&self) -> usize {
        self.pulls().len()
    }
}

/// Removes its chat from [`AppState`] on drop, but only if the entry still
/// belongs to this chat (it may have been cancelled and the id reused).
pub struct ChatGuard<'a> {
    state: &'a AppState,
    request_id: String,
    token: u64,
}

impl Drop for ChatGuard<'_> {
    fn drop(&mut self) {
        let mut chats = self.state.chats();
        if chats
            .get(&self.request_id)
            .is_some_and(|c| c.token == self.token)
        {
            chats.remove(&self.request_id);
        }
    }
}

/// Removes its download from [`AppState`] on drop (see [`ChatGuard`]).
pub struct PullGuard<'a> {
    state: &'a AppState,
    request_id: String,
    token: u64,
}

impl Drop for PullGuard<'_> {
    fn drop(&mut self) {
        let mut pulls = self.state.pulls();
        if pulls
            .get(&self.request_id)
            .is_some_and(|p| p.token == self.token)
        {
            pulls.remove(&self.request_id);
        }
    }
}

/// Request ids are chosen by the UI; accept only short, simple ones.
pub fn validate_request_id(id: &str) -> Result<(), ProviderError> {
    let ok = (1..=MAX_REQUEST_ID_LEN).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    if ok {
        Ok(())
    } else {
        Err(ProviderError::InvalidRequest(format!(
            "request id must be 1-{MAX_REQUEST_ID_LEN} characters of A-Z, a-z, 0-9 or '-'"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;

    fn with_url(url: Option<&str>) -> AppState {
        AppState::new(url, None, None, Arc::new(MemoryStore::default()))
    }

    fn state() -> AppState {
        with_url(None)
    }

    #[test]
    fn request_id_validation() {
        for ok in ["a", "abc-123", "A-Z-0-9", &"x".repeat(64)] {
            assert!(validate_request_id(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            &"x".repeat(65),
            "has space",
            "under_score",
            "dot.dot",
            "slash/",
            "ünï",
            "line\nbreak",
        ] {
            let err = validate_request_id(bad).unwrap_err();
            assert_eq!(err.code(), "invalidRequest", "{bad:?}");
        }
    }

    #[test]
    fn invalid_ollama_url_falls_back_with_a_warning() {
        let s = with_url(Some("http://user:pw@host:1"));
        assert_eq!(s.warnings().len(), 1);
        assert!(s.warnings()[0].contains(OLLAMA_URL_ENV));
        assert!(!s.warnings()[0].contains("pw@"));
        let entries = s.providers.entries();
        assert_eq!(entries[0].info.endpoint, "http://127.0.0.1:11434/");

        let s = with_url(Some("not a url"));
        assert_eq!(s.warnings().len(), 1);
    }

    #[test]
    fn valid_or_absent_ollama_url_has_no_warning() {
        assert!(state().warnings().is_empty());
        assert!(with_url(Some("  ")).warnings().is_empty());
        let s = with_url(Some("http://localhost:9999"));
        assert!(s.warnings().is_empty());
        assert_eq!(
            s.providers.entries()[0].info.endpoint,
            "http://localhost:9999/"
        );
    }

    #[test]
    fn duplicate_request_ids_are_rejected() {
        let s = state();
        let (_guard, _reg) = s.begin_chat("same").unwrap();
        let err = s.begin_chat("same").err().unwrap();
        assert_eq!(err.code(), "invalidRequest");
        assert_eq!(s.running_chats(), 1);
    }

    #[test]
    fn a_chat_takes_messages_only_while_it_has_tools_and_runs() {
        let s = state();
        let steer = |id: &str| Steer {
            id: id.into(),
            text: "x".into(),
        };
        assert!(!s.steer_chat("a", steer("1")));
        let (guard, _reg) = s.begin_chat("a").unwrap();
        assert!(!s.steer_chat("a", steer("1")));
        s.accept_steering("a");
        for i in 0..MAX_STEERING {
            assert!(s.steer_chat("a", steer(&i.to_string())));
        }
        assert!(!s.steer_chat("a", steer("one too many")));
        assert_eq!(s.take_steering("a").len(), MAX_STEERING);
        assert!(s.take_steering("a").is_empty());
        assert!(s.steer_chat("a", steer("again")));
        drop(guard);
        assert!(!s.steer_chat("a", steer("late")));
    }

    #[test]
    fn guard_unregisters_on_drop() {
        let s = state();
        let (guard, _reg) = s.begin_chat("a").unwrap();
        assert_eq!(s.running_chats(), 1);
        drop(guard);
        assert_eq!(s.running_chats(), 0);
        assert!(s.begin_chat("a").is_ok());
    }

    #[test]
    fn guard_leaves_a_newer_chat_with_the_same_id_alone() {
        let s = state();
        let (old, _old_reg) = s.begin_chat("a").unwrap();
        assert!(s.cancel_chat("a"));
        let (_new, _new_reg) = s.begin_chat("a").unwrap();
        drop(old);
        assert_eq!(s.running_chats(), 1, "stale guard removed the new chat");
        assert!(s.cancel_chat("a"));
        assert!(!s.cancel_chat("a"));
    }

    #[test]
    fn concurrent_chats_are_capped() {
        let s = state();
        let mut held = Vec::new();
        for i in 0..MAX_CONCURRENT_CHATS {
            held.push(s.begin_chat(&format!("chat-{i}")).unwrap());
        }
        let err = s.begin_chat("one-too-many").err().unwrap();
        assert_eq!(err.code(), "invalidRequest");
        held.pop();
        assert!(s.begin_chat("fits-again").is_ok());
    }

    #[test]
    fn pulls_are_limited_and_unique_per_provider_and_model() {
        let s = state();
        let (g1, _r1) = s.begin_pull("p1", "ollama", "llama3").unwrap();
        // Same model on the same provider.
        let err = s.begin_pull("p2", "ollama", "llama3").err().unwrap();
        assert_eq!(err.code(), "invalidRequest");
        // Same id.
        assert_eq!(
            s.begin_pull("p1", "ollama", "other").err().unwrap().code(),
            "invalidRequest"
        );
        // Same model name on another provider is a different download.
        let (_g2, _r2) = s.begin_pull("p2", "remote-ollama", "llama3").unwrap();
        assert_eq!(s.running_pulls(), 2);
        let err = s.begin_pull("p3", "ollama", "third").err().unwrap();
        assert!(err.to_string().contains("too many downloads"), "{err}");
        drop(g1);
        assert!(s.begin_pull("p3", "ollama", "third").is_ok());
        assert_eq!(
            s.begin_pull("bad id", "ollama", "x").err().unwrap().code(),
            "invalidRequest"
        );
    }

    #[test]
    fn is_pulling_matches_provider_and_model() {
        let s = state();
        assert!(!s.is_pulling("ollama", "m"));
        let (guard, _reg) = s.begin_pull("p", "ollama", "m").unwrap();
        assert!(s.is_pulling("ollama", "m"));
        assert!(!s.is_pulling("ollama", "other"));
        assert!(!s.is_pulling("remote-ollama", "m"));
        drop(guard);
        assert!(!s.is_pulling("ollama", "m"));
    }

    #[test]
    fn cancel_pull_aborts_and_stale_guards_leave_new_pulls_alone() {
        use futures_util::future::Abortable;
        let s = state();
        let (old, reg) = s.begin_pull("a", "ollama", "m").unwrap();
        let pending = Abortable::new(std::future::pending::<()>(), reg);
        assert!(s.cancel_pull("a"));
        assert!(!s.cancel_pull("a"));
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert!(rt.block_on(pending).is_err());
        let (_new, _reg) = s.begin_pull("a", "ollama", "m").unwrap();
        drop(old);
        assert_eq!(s.running_pulls(), 1, "stale guard removed the new pull");
    }

    #[test]
    fn abort_everything_stops_chats_and_pulls() {
        let s = state();
        let (_c, _cr) = s.begin_chat("c").unwrap();
        let (_p, _pr) = s.begin_pull("p", "ollama", "m").unwrap();
        s.abort_everything();
        assert_eq!(s.running_chats(), 0);
        assert_eq!(s.running_pulls(), 0);
    }

    #[test]
    fn store_is_available_and_starts_with_defaults() {
        let s = state();
        assert_eq!(
            s.store.settings().unwrap(),
            sky_store::AppSettings::default()
        );
        assert_eq!(s.active_hotkey(), DEFAULT_HOTKEY);
    }

    #[test]
    fn stored_hotkey_becomes_the_initial_active_one() {
        let dir = std::env::temp_dir().join(format!("sky-state-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        {
            let s = AppState::new(None, None, Some(&dir), Arc::new(MemoryStore::default()));
            s.store
                .update(serde_json::from_value(serde_json::json!({"hotkey": "Alt+Space"})).unwrap())
                .unwrap();
        }
        let s = AppState::new(None, None, Some(&dir), Arc::new(MemoryStore::default()));
        assert_eq!(s.active_hotkey(), "Alt+Space");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn abort_all_stops_registered_chats() {
        use futures_util::future::Abortable;
        let s = state();
        let (_g1, r1) = s.begin_chat("a").unwrap();
        let (_g2, r2) = s.begin_chat("b").unwrap();
        let pending1 = Abortable::new(std::future::pending::<()>(), r1);
        let pending2 = Abortable::new(std::future::pending::<()>(), r2);
        assert_eq!(s.abort_all(), 2);
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        assert!(rt.block_on(pending1).is_err());
        assert!(rt.block_on(pending2).is_err());
    }
}
