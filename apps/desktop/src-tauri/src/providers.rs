//! Configured provider instances: the built-in Ollama entry plus providers
//! the user added. Configuration lives in `providers.json` (no secrets);
//! API keys live in the OS credential store (see [`crate::secrets`]).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sky_providers::ollama::DEFAULT_BASE_URL;
use sky_providers::{
    build_provider, preset, Provider, ProviderConfig, ProviderError, ProviderInfo, ProviderKind,
    ProviderRegistry, ProviderStatus,
};

use crate::secrets::{account_for, SecretStore};

/// Id of the always-present local Ollama provider.
pub const BUILTIN_OLLAMA_ID: &str = "ollama";
const CONFIG_FILE: &str = "providers.json";
const CONFIG_VERSION: u32 = 1;
/// More than enough for any real setup; bounds the config file and UI.
const MAX_PROVIDERS: usize = 64;
const MAX_NAME_CHARS: usize = 80;
const MAX_URL_LEN: usize = 2048;
const MAX_KEY_LEN: usize = 8192;

/// A provider as the UI sees it. Never carries the key itself.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderEntry {
    #[serde(flatten)]
    pub info: ProviderInfo,
    pub preset: String,
    pub requires_api_key: bool,
    pub has_api_key: bool,
    pub removable: bool,
    /// Whether the provider can install and delete models itself.
    pub can_manage_models: bool,
    /// `true` only for the built-in Ollama entry while `SKY_OLLAMA_URL`
    /// overrides its endpoint; the URL cannot be changed from the UI then.
    pub endpoint_locked: bool,
    /// `true` when the endpoint is plain `http://` to a host other than this
    /// machine: messages and API keys would travel unencrypted.
    pub insecure_transport: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiscoveredProvider {
    pub preset: String,
    pub base_url: String,
    pub reachable: bool,
}

#[derive(Serialize, Deserialize)]
struct ConfigFile {
    version: u32,
    providers: Vec<serde_json::Value>,
}

/// Result of reading `providers.json`.
#[derive(Default)]
struct ReadConfig {
    providers: Vec<(ProviderConfig, serde_json::Value)>,
    unparsed: Vec<serde_json::Value>,
    write_block: Option<String>,
}

struct Instance {
    config: ProviderConfig,
    entry: ProviderEntry,
}

pub struct ProviderManager {
    registry: RwLock<ProviderRegistry>,
    /// Built-in first, then user providers in the order they were added.
    instances: Mutex<Vec<Instance>>,
    /// Entries from `providers.json` that could not be loaded. They are
    /// written back unchanged so a bad entry never loses the user's data.
    unloaded: Mutex<Vec<serde_json::Value>>,
    /// Set when `providers.json` exists but must not be overwritten
    /// (unreadable, or written by a newer Sky). Holds the reason.
    write_block: Option<String>,
    config_path: Option<PathBuf>,
    secrets: Arc<dyn SecretStore>,
    id_counter: AtomicU64,
    /// Name and base URL the user chose for the built-in Ollama entry, as
    /// stored in `providers.json` (an entry with the built-in id).
    builtin_saved: Mutex<Option<ProviderConfig>>,
    /// Endpoint forced by `SKY_OLLAMA_URL`, if it was valid.
    env_url: Option<String>,
    /// Asks the user outside the WebView before a provider may send chats to
    /// another machine (R-08). Without one (tests, headless tools) the
    /// window's `confirm_remote` flag alone decides.
    remote_consent: RwLock<Option<Arc<RemoteConsent>>>,
}

enum BuiltinUpdate {
    Done(ProviderEntry),
    /// The new endpoint is remote and needs the user's confirmation first.
    Ask(ProviderInfo),
}

/// Shows the user where chats will go and returns whether they agreed.
/// Called from a blocking worker thread, never from the async runtime.
pub type RemoteConsent = dyn Fn(&ProviderInfo) -> bool + Send + Sync;

impl ProviderManager {
    /// Loads the built-in Ollama provider (at `ollama_url` or the default)
    /// and the user's providers from `config_dir`. Problems are returned as
    /// warnings for the UI; they never prevent startup.
    pub fn load(
        ollama_url: Option<&str>,
        config_dir: Option<&Path>,
        secrets: Arc<dyn SecretStore>,
    ) -> (Self, Vec<String>) {
        let mut warnings = Vec::new();
        let config_path = config_dir.map(|d| d.join(CONFIG_FILE));
        let read = match &config_path {
            Some(path) => read_config(path, &mut warnings),
            None => ReadConfig::default(),
        };
        let mut builtin = builtin_ollama(ollama_url, &mut warnings);
        let env_url = builtin.base_url.clone();
        let mut providers = read.providers;
        let mut unloaded = read.unparsed;

        // An entry with the built-in id holds the user's changes to the
        // built-in provider (name and base URL).
        let mut saved = None;
        let override_pos = providers
            .iter()
            .position(|(c, _)| c.id == BUILTIN_OLLAMA_ID && c.preset == builtin.preset);
        if let Some((saved_config, raw)) = override_pos.map(|i| providers.remove(i)) {
            let mut candidate = builtin.clone();
            candidate.name.clone_from(&saved_config.name);
            if env_url.is_none() {
                candidate.base_url.clone_from(&saved_config.base_url);
            }
            match build_provider(&candidate, None) {
                Ok(_) => {
                    builtin = candidate;
                    saved = Some(saved_config);
                }
                Err(e) => {
                    warnings.push(format!(
                        "Ignored the saved settings of the built-in Ollama provider: {e}"
                    ));
                    unloaded.push(raw);
                }
            }
        }

        let manager = Self {
            registry: RwLock::new(ProviderRegistry::new()),
            instances: Mutex::new(Vec::new()),
            unloaded: Mutex::new(unloaded),
            write_block: read.write_block,
            config_path,
            secrets,
            id_counter: AtomicU64::new(0),
            builtin_saved: Mutex::new(saved),
            env_url,
            remote_consent: RwLock::new(None),
        };

        match build_provider(&builtin, None) {
            Ok(provider) => manager.install_built(builtin, provider, false, false),
            Err(e) => warnings.push(format!("The built-in Ollama provider is unavailable: {e}")),
        }

        for (config, raw) in providers {
            if config.id == BUILTIN_OLLAMA_ID || manager.contains(&config.id) {
                warnings.push(format!("Ignored duplicate provider id {:?}.", config.id));
                manager.keep_unloaded(raw);
                continue;
            }
            let key = match manager.secrets.get(&account_for(&config.id)) {
                Ok(key) => key,
                Err(e) => {
                    warnings.push(format!(
                        "Could not read the API key for {}: {e}",
                        label(&config)
                    ));
                    None
                }
            };
            match build_provider(&config, key.clone()) {
                Ok(provider) => manager.install_built(config, provider, key.is_some(), true),
                Err(e) => {
                    warnings.push(format!("Skipped provider {}: {e}", label(&config)));
                    manager.keep_unloaded(raw);
                }
            }
        }
        for w in &warnings {
            tracing::warn!("{w}");
        }
        (manager, warnings)
    }

    pub fn get(&self, id: &str) -> Result<Arc<dyn Provider>, ProviderError> {
        self.registry().get(id)
    }

    pub fn entries(&self) -> Vec<ProviderEntry> {
        self.instances().iter().map(|i| i.entry.clone()).collect()
    }

    /// Installs the out-of-WebView confirmation for remote providers.
    pub fn set_remote_consent(
        &self,
        consent: impl Fn(&ProviderInfo) -> bool + Send + Sync + 'static,
    ) {
        *self
            .remote_consent
            .write()
            .unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(consent));
    }

    fn has_remote_consent(&self) -> bool {
        self.remote_consent
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
    }

    /// A remote provider needs the window's confirmation and, when a
    /// confirmation outside the WebView is installed, the user's answer
    /// there too. A WebView that sends `confirm_remote: true` on its own
    /// therefore cannot add a remote provider.
    fn check_remote_consent(
        &self,
        info: &ProviderInfo,
        confirmed: bool,
    ) -> Result<(), ProviderError> {
        check_remote_consent(info, confirmed)?;
        if info.kind != ProviderKind::Remote {
            return Ok(());
        }
        let consent = self
            .remote_consent
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match consent {
            Some(ask) if !ask(info) => Err(ProviderError::InvalidRequest(format!(
                "sending chats to {} was not confirmed",
                host_of(&info.endpoint)
            ))),
            _ => Ok(()),
        }
    }

    /// Adds a provider. A remote provider needs `confirm_remote` (the user
    /// confirmed where messages will go). The key, if any, is stored before
    /// anything else changes, so a failing credential store leaves no
    /// half-added provider.
    pub fn add(
        &self,
        preset_id: &str,
        name: Option<String>,
        base_url: Option<String>,
        api_key: Option<String>,
        confirm_remote: bool,
    ) -> Result<ProviderEntry, ProviderError> {
        let preset = preset(preset_id).ok_or_else(|| {
            ProviderError::InvalidRequest(format!("unknown preset {preset_id:?}"))
        })?;
        if self.instances().len() >= MAX_PROVIDERS {
            return Err(ProviderError::InvalidRequest(format!(
                "at most {MAX_PROVIDERS} providers can be configured"
            )));
        }
        let config = ProviderConfig {
            id: self.new_id(preset.preset),
            preset: preset.preset.to_owned(),
            name: clean_name(name)?,
            base_url: clean_url(base_url)?,
        };
        let key = clean_key(api_key)?;
        let provider = build_provider(&config, key.clone())?;
        let info = provider.info();
        self.check_remote_consent(&info, confirm_remote)?;
        check_key_transport(&info, key.is_some())?;
        if let Some(key) = &key {
            self.store_key(&config.id, key)?;
        }
        let saved = {
            let mut instances = self.instances();
            let mut next = user_configs(&instances);
            next.push(config.clone());
            self.write_config(&next).map(|()| {
                let entry = entry_for(&config, provider.as_ref(), key.is_some(), true);
                self.registry_mut().register(provider);
                instances.push(Instance {
                    config: config.clone(),
                    entry: entry.clone(),
                });
                entry
            })
        };
        if saved.is_err() && key.is_some() {
            let _ = self.secrets.delete(&account_for(&config.id));
        }
        saved
    }

    /// Changes name and/or base URL of a user provider. Pointing a provider
    /// at a different remote host needs `confirm_remote` again.
    pub fn update(
        &self,
        id: &str,
        name: Option<String>,
        base_url: Option<String>,
        confirm_remote: bool,
    ) -> Result<ProviderEntry, ProviderError> {
        if id == BUILTIN_OLLAMA_ID {
            return self.update_builtin(name, base_url, confirm_remote);
        }
        let (mut config, old) = self.user_instance(id)?;
        if name.is_some() {
            config.name = clean_name(name)?;
        }
        if base_url.is_some() {
            config.base_url = clean_url(base_url)?;
        }
        let key = self.read_key(id)?;
        let provider = build_provider(&config, key.clone())?;
        let info = provider.info();
        if info.endpoint != old.info.endpoint || info.kind != old.info.kind {
            self.check_remote_consent(&info, confirm_remote)?;
        }
        check_key_transport(&info, key.is_some())?;

        let mut instances = self.instances();
        let index = user_position(&instances, id)?;
        let next: Vec<_> = user_configs(&instances)
            .into_iter()
            .map(|c| if c.id == id { config.clone() } else { c })
            .collect();
        self.write_config(&next)?;
        let entry = entry_for(&config, provider.as_ref(), key.is_some(), true);
        self.registry_mut().register(provider);
        instances[index] = Instance {
            config,
            entry: entry.clone(),
        };
        Ok(entry)
    }

    /// Changes name and/or base URL of the built-in Ollama entry. The choice
    /// is saved in `providers.json` under the built-in id. `SKY_OLLAMA_URL`
    /// keeps priority over a saved URL, so while it is set the URL cannot be
    /// changed here.
    fn update_builtin(
        &self,
        name: Option<String>,
        base_url: Option<String>,
        confirm_remote: bool,
    ) -> Result<ProviderEntry, ProviderError> {
        // The confirmation outside the WebView waits for the user, so it is
        // asked without the instances lock; the update then runs again for
        // exactly the endpoint the user saw.
        match self.update_builtin_once(name.clone(), base_url.clone(), confirm_remote, None)? {
            BuiltinUpdate::Done(entry) => Ok(entry),
            BuiltinUpdate::Ask(info) => {
                self.check_remote_consent(&info, confirm_remote)?;
                match self.update_builtin_once(
                    name,
                    base_url,
                    confirm_remote,
                    Some(&info.endpoint),
                )? {
                    BuiltinUpdate::Done(entry) => Ok(entry),
                    BuiltinUpdate::Ask(_) => Err(ProviderError::InvalidRequest(
                        "the provider changed while the confirmation was open; try again".into(),
                    )),
                }
            }
        }
    }

    fn update_builtin_once(
        &self,
        name: Option<String>,
        base_url: Option<String>,
        confirm_remote: bool,
        confirmed_endpoint: Option<&str>,
    ) -> Result<BuiltinUpdate, ProviderError> {
        // Take the instances lock before reading the saved entry, so two
        // concurrent updates cannot both start from the same saved state.
        let mut instances = self.instances();
        let mut next = self.saved_builtin().unwrap_or_else(|| ProviderConfig {
            id: BUILTIN_OLLAMA_ID.into(),
            preset: "ollama".into(),
            name: String::new(),
            base_url: None,
        });
        if name.is_some() {
            next.name = clean_name(name)?;
        }
        let mut effective = next.clone();
        if let Some(env) = &self.env_url {
            // Sending the URL the UI already shows is not a change. An empty
            // URL clears the saved override (which the variable hides).
            let clearing = base_url.is_some();
            let asked = clean_url(base_url)?;
            if asked
                .as_deref()
                .is_some_and(|u| !same_url(u, env) && Some(u) != next.base_url.as_deref())
            {
                return Err(ProviderError::InvalidRequest(format!(
                    "{} is set and overrides the Ollama endpoint; unset it to change the URL here",
                    crate::state::OLLAMA_URL_ENV
                )));
            }
            if clearing && asked.is_none() {
                next.base_url = None;
            }
            effective.base_url = Some(env.clone());
        } else if base_url.is_some() {
            next.base_url = clean_url(base_url)?.filter(|u| !same_url(u, DEFAULT_BASE_URL));
            effective.base_url.clone_from(&next.base_url);
        }
        let provider = build_provider(&effective, None)?;
        let info = provider.info();

        let index = instances
            .iter()
            .position(|i| i.config.id == BUILTIN_OLLAMA_ID)
            .ok_or_else(|| ProviderError::UnknownProvider(BUILTIN_OLLAMA_ID.into()))?;
        let old = &instances[index].entry.info;
        if info.endpoint != old.endpoint || info.kind != old.kind {
            check_remote_consent(&info, confirm_remote)?;
            if info.kind == ProviderKind::Remote
                && self.has_remote_consent()
                && confirmed_endpoint != Some(info.endpoint.as_str())
            {
                return Ok(BuiltinUpdate::Ask(info));
            }
        }
        let saved = (!next.name.is_empty() || next.base_url.is_some()).then_some(next);
        self.write_file(&user_configs(&instances), saved.as_ref())?;
        *self.builtin_saved.lock().unwrap_or_else(|e| e.into_inner()) = saved;
        let mut entry = entry_for(&effective, provider.as_ref(), false, false);
        entry.endpoint_locked = self.env_url.is_some();
        self.registry_mut().register(provider);
        instances[index] = Instance {
            config: effective,
            entry: entry.clone(),
        };
        Ok(BuiltinUpdate::Done(entry))
    }

    /// Stores (or, with an empty key, deletes) a provider's API key.
    pub fn set_api_key(&self, id: &str, api_key: &str) -> Result<ProviderEntry, ProviderError> {
        let (config, _) = self.user_instance(id)?;
        let key = clean_key(Some(api_key.to_owned()))?;
        let provider = build_provider(&config, key.clone())?;
        let info = provider.info();
        check_key_transport(&info, key.is_some())?;
        // Credential-store calls can block (e.g. an unlock prompt): never
        // hold the instance lock across them.
        match &key {
            Some(key) => self.store_key(id, key)?,
            None => self
                .secrets
                .delete(&account_for(id))
                .map_err(ProviderError::Config)?,
        }
        let mut instances = self.instances();
        let index = user_position(&instances, id)?;
        let entry = entry_for(&config, provider.as_ref(), key.is_some(), true);
        self.registry_mut().register(provider);
        instances[index].entry = entry.clone();
        Ok(entry)
    }

    /// Removes a user provider and its stored key.
    pub fn remove(&self, id: &str) -> Result<(), ProviderError> {
        {
            let mut instances = self.instances();
            let index = user_position(&instances, id)?;
            let next: Vec<_> = user_configs(&instances)
                .into_iter()
                .filter(|c| c.id != id)
                .collect();
            self.write_config(&next)?;
            instances.remove(index);
            self.registry_mut().remove(id);
        }
        if let Err(e) = self.secrets.delete(&account_for(id)) {
            tracing::warn!("provider {id} removed, but its key could not be deleted: {e}");
        }
        Ok(())
    }

    fn user_instance(&self, id: &str) -> Result<(ProviderConfig, ProviderEntry), ProviderError> {
        let instances = self.instances();
        let index = user_position(&instances, id)?;
        Ok((
            instances[index].config.clone(),
            instances[index].entry.clone(),
        ))
    }

    fn keep_unloaded(&self, raw: serde_json::Value) {
        self.unloaded
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(raw);
    }

    fn install_built(
        &self,
        config: ProviderConfig,
        provider: Arc<dyn Provider>,
        has_key: bool,
        removable: bool,
    ) {
        let mut entry = entry_for(&config, provider.as_ref(), has_key, removable);
        entry.endpoint_locked = config.id == BUILTIN_OLLAMA_ID && self.env_url.is_some();
        self.registry_mut().register(provider);
        self.instances().push(Instance { config, entry });
    }

    fn contains(&self, id: &str) -> bool {
        self.instances().iter().any(|i| i.config.id == id)
    }

    fn read_key(&self, id: &str) -> Result<Option<String>, ProviderError> {
        self.secrets
            .get(&account_for(id))
            .map_err(ProviderError::Config)
    }

    fn store_key(&self, id: &str, key: &str) -> Result<(), ProviderError> {
        self.secrets
            .set(&account_for(id), key)
            .map_err(|e| ProviderError::Config(format!("API key not saved: {e}")))
    }

    fn new_id(&self, preset: &str) -> String {
        let stem: String = preset
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect();
        loop {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.subsec_nanos())
                .unwrap_or_default();
            let n = self.id_counter.fetch_add(1, Ordering::Relaxed);
            let suffix = (u64::from(nanos) ^ n.rotate_left(32)) & 0xff_ffff;
            let id = format!("{stem}-{suffix:06x}");
            if !self.contains(&id) {
                return id;
            }
        }
    }

    /// Writes the user providers (plus entries that could not be loaded)
    /// atomically: temporary file, flush to disk, then rename.
    fn write_config(&self, providers: &[ProviderConfig]) -> Result<(), ProviderError> {
        let builtin = self.saved_builtin();
        self.write_file(providers, builtin.as_ref())
    }

    fn saved_builtin(&self) -> Option<ProviderConfig> {
        self.builtin_saved
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn write_file(
        &self,
        providers: &[ProviderConfig],
        builtin: Option<&ProviderConfig>,
    ) -> Result<(), ProviderError> {
        let Some(path) = &self.config_path else {
            return Ok(());
        };
        if let Some(reason) = &self.write_block {
            return Err(ProviderError::Config(format!(
                "provider settings are read-only this session: {reason}"
            )));
        }
        let mut entries = Vec::with_capacity(providers.len() + 1);
        for p in builtin.into_iter().chain(providers) {
            entries.push(
                serde_json::to_value(p)
                    .map_err(|e| ProviderError::Config(format!("serialising providers: {e}")))?,
            );
        }
        entries.extend(
            self.unloaded
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .cloned(),
        );
        let file = ConfigFile {
            version: CONFIG_VERSION,
            providers: entries,
        };
        let json = serde_json::to_vec_pretty(&file)
            .map_err(|e| ProviderError::Config(format!("serialising providers: {e}")))?;
        let io =
            |e: std::io::Error| ProviderError::Config(format!("saving {}: {e}", path.display()));
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(io)?;
        }
        let tmp = path.with_extension("json.tmp");
        {
            // Owner-only on Unix: the file lists the services the user talks
            // to. The mode applies when the file is created.
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut f = options.open(&tmp).map_err(io)?;
            f.write_all(&json).map_err(io)?;
            f.sync_all().map_err(io)?;
        }
        std::fs::rename(&tmp, path).map_err(io)?;
        #[cfg(unix)]
        if let Some(dir) = path.parent() {
            if let Ok(d) = std::fs::File::open(dir) {
                let _ = d.sync_all();
            }
        }
        Ok(())
    }

    fn registry(&self) -> std::sync::RwLockReadGuard<'_, ProviderRegistry> {
        self.registry.read().unwrap_or_else(|e| e.into_inner())
    }

    fn registry_mut(&self) -> std::sync::RwLockWriteGuard<'_, ProviderRegistry> {
        self.registry.write().unwrap_or_else(|e| e.into_inner())
    }

    fn instances(&self) -> MutexGuard<'_, Vec<Instance>> {
        self.instances.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// Probes the local presets on their default addresses.
pub async fn discover_local() -> Vec<DiscoveredProvider> {
    let candidates: Vec<_> = sky_providers::presets()
        .into_iter()
        .filter(|p| p.kind == ProviderKind::Local && p.preset != "custom")
        .filter_map(|p| Some((p.preset, p.default_base_url?)))
        .collect();
    let probes = candidates.into_iter().map(|(preset, url)| async move {
        let config = ProviderConfig {
            id: format!("probe-{}", preset.to_ascii_lowercase()),
            preset: preset.to_owned(),
            name: String::new(),
            base_url: Some(url.to_owned()),
        };
        let reachable = match build_provider(&config, None) {
            Ok(p) => matches!(p.status().await, ProviderStatus::Available { .. }),
            Err(_) => false,
        };
        DiscoveredProvider {
            preset: preset.to_owned(),
            base_url: url.to_owned(),
            reachable,
        }
    });
    futures_util::future::join_all(probes).await
}

fn builtin_ollama(url: Option<&str>, warnings: &mut Vec<String>) -> ProviderConfig {
    let mut config = ProviderConfig {
        id: BUILTIN_OLLAMA_ID.into(),
        preset: "ollama".into(),
        name: String::new(),
        base_url: None,
    };
    if let Some(url) = url.map(str::trim).filter(|u| !u.is_empty()) {
        config.base_url = Some(url.to_owned());
        if let Err(e) = build_provider(&config, None) {
            warnings.push(format!(
                "{} is not usable ({e}); using the default {DEFAULT_BASE_URL} instead.",
                crate::state::OLLAMA_URL_ENV
            ));
            config.base_url = None;
        }
    }
    config
}

fn read_config(path: &Path, warnings: &mut Vec<String>) -> ReadConfig {
    let mut out = ReadConfig::default();
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return out,
        Err(e) => {
            let reason = format!("{} could not be read ({e})", path.display());
            warnings.push(format!(
                "{reason}; provider changes are disabled until it is fixed."
            ));
            out.write_block = Some(reason);
            return out;
        }
    };
    match serde_json::from_str::<ConfigFile>(&text) {
        Ok(file) if file.version == CONFIG_VERSION => {
            for raw in file.providers {
                match serde_json::from_value::<ProviderConfig>(raw.clone()) {
                    Ok(config) => out.providers.push((config, raw)),
                    Err(e) => {
                        warnings.push(format!("Skipped an invalid provider entry: {e}"));
                        out.unparsed.push(raw);
                    }
                }
            }
        }
        Ok(file) => {
            let reason = format!(
                "{} has version {}, which this version of Sky does not understand",
                path.display(),
                file.version
            );
            warnings.push(format!(
                "{reason}; it was not loaded and will not be changed."
            ));
            out.write_block = Some(reason);
        }
        Err(e) => {
            // Not even the envelope parses: move it aside so a later save
            // cannot destroy whatever the user had.
            let backup = path.with_extension(format!(
                "json.invalid-{}",
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or_default()
            ));
            match std::fs::rename(path, &backup) {
                Ok(()) => warnings.push(format!(
                    "{} is not valid ({e}). It was moved to {}.",
                    path.display(),
                    backup.display()
                )),
                Err(move_err) => {
                    let reason = format!("{} is not valid ({e})", path.display());
                    warnings.push(format!(
                        "{reason} and could not be moved aside ({move_err}); provider changes are disabled."
                    ));
                    out.write_block = Some(reason);
                }
            }
        }
    }
    out
}

/// Remote providers receive the user's messages; adding or re-pointing one
/// needs an explicit confirmation from the UI.
fn check_remote_consent(info: &ProviderInfo, confirmed: bool) -> Result<(), ProviderError> {
    if info.kind == ProviderKind::Remote && !confirmed {
        return Err(ProviderError::InvalidRequest(format!(
            "messages to this provider leave this device (sent to {}); confirmation is required",
            host_of(&info.endpoint)
        )));
    }
    Ok(())
}

/// API keys go to other machines only over https.
fn check_key_transport(info: &ProviderInfo, has_key: bool) -> Result<(), ProviderError> {
    if has_key && info.kind == ProviderKind::Remote && info.endpoint.starts_with("http://") {
        return Err(ProviderError::InvalidRequest(
            "API keys are only sent over https to other machines".into(),
        ));
    }
    Ok(())
}

/// Compares two URLs ignoring surrounding spaces and trailing slashes.
fn same_url(a: &str, b: &str) -> bool {
    a.trim().trim_end_matches('/') == b.trim().trim_end_matches('/')
}

pub(crate) fn host_of(endpoint: &str) -> String {
    url::Url::parse(endpoint)
        .ok()
        .and_then(|u| u.host_str().map(str::to_owned))
        .unwrap_or_else(|| endpoint.to_owned())
}

fn entry_for(
    config: &ProviderConfig,
    provider: &dyn Provider,
    has_api_key: bool,
    removable: bool,
) -> ProviderEntry {
    let info = provider.info();
    ProviderEntry {
        preset: config.preset.clone(),
        requires_api_key: preset(&config.preset).is_some_and(|p| p.requires_api_key),
        has_api_key,
        removable,
        can_manage_models: provider.model_manager().is_some(),
        endpoint_locked: false,
        insecure_transport: sky_providers::is_insecure_endpoint(&info.endpoint),
        info,
    }
}

fn user_configs(instances: &[Instance]) -> Vec<ProviderConfig> {
    instances
        .iter()
        .filter(|i| i.entry.removable)
        .map(|i| i.config.clone())
        .collect()
}

/// Index into `instances` of a user-added (removable) provider.
fn user_position(instances: &[Instance], id: &str) -> Result<usize, ProviderError> {
    match instances.iter().position(|i| i.config.id == id) {
        Some(i) if instances[i].entry.removable => Ok(i),
        Some(_) => Err(ProviderError::InvalidRequest(format!(
            "provider {id:?} is built in and cannot be changed here"
        ))),
        None => Err(ProviderError::UnknownProvider(id.to_owned())),
    }
}

fn label(config: &ProviderConfig) -> String {
    if config.name.trim().is_empty() {
        format!("{:?}", config.id)
    } else {
        format!("{:?} ({})", config.name.trim(), config.id)
    }
}

fn clean_name(name: Option<String>) -> Result<String, ProviderError> {
    let name = name.unwrap_or_default().trim().to_owned();
    if name.chars().count() > MAX_NAME_CHARS || name.chars().any(char::is_control) {
        return Err(ProviderError::InvalidRequest(format!(
            "name must be at most {MAX_NAME_CHARS} characters without control characters"
        )));
    }
    Ok(name)
}

fn clean_url(url: Option<String>) -> Result<Option<String>, ProviderError> {
    let url = url.map(|u| u.trim().to_owned()).filter(|u| !u.is_empty());
    if url.as_ref().is_some_and(|u| u.len() > MAX_URL_LEN) {
        return Err(ProviderError::InvalidRequest(format!(
            "base URL must be at most {MAX_URL_LEN} characters"
        )));
    }
    Ok(url)
}

fn clean_key(key: Option<String>) -> Result<Option<String>, ProviderError> {
    let key = key.map(|k| k.trim().to_owned()).filter(|k| !k.is_empty());
    if let Some(k) = &key {
        if k.len() > MAX_KEY_LEN || k.chars().any(|c| c.is_control() || c.is_whitespace()) {
            return Err(ProviderError::InvalidRequest(
                "API key must be a single line without spaces".into(),
            ));
        }
    }
    Ok(key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::secrets::MemoryStore;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn manager(dir: &Path) -> (ProviderManager, Vec<String>) {
        ProviderManager::load(None, Some(dir), Arc::new(MemoryStore::default()))
    }

    fn tempdir() -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sky-providers-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn starts_with_builtin_ollama_only() {
        let dir = tempdir();
        let (m, warnings) = manager(&dir);
        assert!(warnings.is_empty());
        let entries = m.entries();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].info.id, BUILTIN_OLLAMA_ID);
        assert!(!entries[0].removable);
        assert!(m.remove(BUILTIN_OLLAMA_ID).is_err());
    }

    #[test]
    fn add_persists_without_secret_and_reloads() {
        let dir = tempdir();
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        let (m, _) = ProviderManager::load(None, Some(&dir), secrets.clone());
        let entry = m
            .add(
                "openai",
                Some("Work".into()),
                None,
                Some("sk-secret-1".into()),
                true,
            )
            .unwrap();
        assert!(entry.has_api_key);
        assert_eq!(entry.info.kind, ProviderKind::Remote);
        assert_eq!(entry.info.name, "Work");

        let file = std::fs::read_to_string(dir.join(CONFIG_FILE)).unwrap();
        assert!(!file.contains("sk-secret-1"), "key leaked into config file");
        assert_eq!(
            secrets
                .get(&account_for(&entry.info.id))
                .unwrap()
                .as_deref(),
            Some("sk-secret-1")
        );

        let (reloaded, warnings) = ProviderManager::load(None, Some(&dir), secrets);
        assert!(warnings.is_empty(), "{warnings:?}");
        let ids: Vec<_> = reloaded.entries().into_iter().map(|e| e.info.id).collect();
        assert_eq!(
            ids,
            vec![BUILTIN_OLLAMA_ID.to_owned(), entry.info.id.clone()]
        );
        assert!(reloaded.entries()[1].has_api_key);
        assert!(reloaded.get(&entry.info.id).is_ok());
    }

    #[test]
    fn key_never_serialised_to_the_ui() {
        let dir = tempdir();
        let (m, _) = manager(&dir);
        let entry = m
            .add(
                "anthropic",
                None,
                None,
                Some(concat!("sk", "-ant-xyz").into()),
                true,
            )
            .unwrap();
        let json = serde_json::to_string(&m.entries()).unwrap();
        assert!(!json.contains(concat!("sk", "-ant-xyz")));
        assert!(json.contains("\"hasApiKey\":true"));
        assert!(json.contains(&format!("\"id\":\"{}\"", entry.info.id)));
    }

    #[test]
    fn unavailable_credential_store_rejects_key_and_adds_nothing() {
        let dir = tempdir();
        let (m, _) = ProviderManager::load(None, Some(&dir), Arc::new(MemoryStore::unavailable()));
        let err = m
            .add("openai", None, None, Some("sk-1".into()), true)
            .unwrap_err();
        assert!(err.to_string().contains("API key not saved"), "{err}");
        assert_eq!(m.entries().len(), 1);
        assert!(!dir.join(CONFIG_FILE).exists());
        // Keyless local providers still work.
        assert!(m.add("lmStudio", None, None, None, true).is_ok());
    }

    #[test]
    fn set_and_clear_key() {
        let dir = tempdir();
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        let (m, _) = ProviderManager::load(None, Some(&dir), secrets.clone());
        let id = m.add("gemini", None, None, None, true).unwrap().info.id;
        assert!(!m.entries()[1].has_api_key);
        assert!(m.set_api_key(&id, "  key-123  ").unwrap().has_api_key);
        assert_eq!(
            secrets.get(&account_for(&id)).unwrap().as_deref(),
            Some("key-123")
        );
        assert!(!m.set_api_key(&id, "").unwrap().has_api_key);
        assert_eq!(secrets.get(&account_for(&id)).unwrap(), None);
        assert!(m.set_api_key(&id, "two words").is_err());
    }

    #[test]
    fn update_and_remove() {
        let dir = tempdir();
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        let (m, _) = ProviderManager::load(None, Some(&dir), secrets.clone());
        let id = m
            .add(
                "custom",
                None,
                Some("http://127.0.0.1:9000/v1".into()),
                Some("k".into()),
                true,
            )
            .unwrap()
            .info
            .id;
        let updated = m
            .update(
                &id,
                Some("Lab".into()),
                Some("https://llm.example.com/v1".into()),
                true,
            )
            .unwrap();
        assert_eq!(updated.info.name, "Lab");
        assert_eq!(updated.info.kind, ProviderKind::Remote);
        m.remove(&id).unwrap();
        assert_eq!(m.entries().len(), 1);
        assert!(m.get(&id).is_err());
        assert_eq!(secrets.get(&account_for(&id)).unwrap(), None);
        let (reloaded, _) = ProviderManager::load(None, Some(&dir), secrets);
        assert_eq!(reloaded.entries().len(), 1);
    }

    #[test]
    fn invalid_input_is_rejected() {
        let dir = tempdir();
        let (m, _) = manager(&dir);
        assert_eq!(
            m.add("nope", None, None, None, true).unwrap_err().code(),
            "invalidRequest"
        );
        assert!(
            m.add("custom", None, None, None, true).is_err(),
            "custom needs a URL"
        );
        assert!(
            m.add(
                "openai",
                None,
                Some("http://api.example.com/v1".into()),
                None,
                true
            )
            .is_err(),
            "hosted presets need https"
        );
        assert!(m
            .add("openai", Some("x".repeat(81)), None, None, true)
            .is_err());
        assert!(m.update("missing", None, None, true).is_err());
        assert_eq!(m.entries().len(), 1);
    }

    #[test]
    fn corrupt_config_is_moved_aside_not_overwritten() {
        let dir = tempdir();
        std::fs::write(dir.join(CONFIG_FILE), "{ not json").unwrap();
        let (m, warnings) = manager(&dir);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(m.entries().len(), 1);
        let moved = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .any(|e| e.file_name().to_string_lossy().contains("invalid-"));
        assert!(moved);
    }

    #[test]
    fn bad_ollama_url_falls_back_with_warning() {
        let (m, warnings) = ProviderManager::load(
            Some("http://user:pw@host:1"),
            None,
            Arc::new(MemoryStore::default()),
        );
        assert_eq!(warnings.len(), 1);
        assert!(!warnings[0].contains("pw@"));
        assert_eq!(m.entries()[0].info.endpoint, format!("{DEFAULT_BASE_URL}/"));
    }

    #[test]
    fn remote_providers_need_confirmation() {
        let dir = tempdir();
        let (m, _) = manager(&dir);
        let err = m.add("openai", None, None, None, false).unwrap_err();
        assert_eq!(err.code(), "invalidRequest");
        assert!(err.to_string().contains("api.openai.com"), "{err}");
        // Local providers need none.
        let id = m.add("lmStudio", None, None, None, false).unwrap().info.id;
        // Re-pointing a local provider at another machine needs it again.
        assert!(m
            .update(&id, None, Some("http://192.168.1.20:1234/v1".into()), false)
            .is_err());
        assert!(m
            .update(&id, None, Some("http://192.168.1.20:1234/v1".into()), true)
            .is_ok());
        // Renaming alone does not.
        assert!(m.update(&id, Some("LAN".into()), None, false).is_ok());
    }

    #[test]
    fn the_native_confirmation_decides_after_the_window_flag() {
        let dir = tempdir();
        let (m, _) = manager(&dir);
        let asked = Arc::new(Mutex::new(Vec::<String>::new()));
        let answer = Arc::new(AtomicBool::new(false));
        {
            let asked = asked.clone();
            let answer = answer.clone();
            m.set_remote_consent(move |info| {
                asked.lock().unwrap().push(info.endpoint.clone());
                answer.load(Ordering::SeqCst)
            });
        }
        // The window's flag alone is not enough once a native question exists.
        let err = m.add("openai", None, None, None, true).unwrap_err();
        assert_eq!(err.code(), "invalidRequest");
        assert!(err.to_string().contains("was not confirmed"), "{err}");
        assert_eq!(m.entries().len(), 1, "nothing was added");
        // Without the window's flag the user is not even asked.
        assert!(m.add("openai", None, None, None, false).is_err());
        assert_eq!(asked.lock().unwrap().len(), 1);
        // Local providers are never asked about.
        let id = m.add("lmStudio", None, None, None, true).unwrap().info.id;
        assert_eq!(asked.lock().unwrap().len(), 1);
        // Re-pointing at another machine asks again; agreeing applies it.
        answer.store(true, Ordering::SeqCst);
        m.update(&id, None, Some("http://192.168.1.20:1234/v1".into()), true)
            .unwrap();
        assert_eq!(asked.lock().unwrap().len(), 2);
        assert!(m.add("openai", None, None, None, true).is_ok());
    }

    #[test]
    fn the_builtin_provider_asks_without_holding_the_provider_lock() {
        let dir = tempdir();
        let (m, _) = manager(&dir);
        let m = Arc::new(m);
        let seen = Arc::new(AtomicBool::new(false));
        {
            let weak = Arc::downgrade(&m);
            let seen = seen.clone();
            m.set_remote_consent(move |_| {
                // Listing providers while the question is open must not block.
                let m = weak.upgrade().unwrap();
                seen.store(m.entries().len() == 1, Ordering::SeqCst);
                true
            });
        }
        let entry = m
            .update(
                BUILTIN_OLLAMA_ID,
                None,
                Some("http://192.168.1.30:11434".into()),
                true,
            )
            .unwrap();
        assert!(seen.load(Ordering::SeqCst));
        assert!(entry.info.endpoint.contains("192.168.1.30"));
    }

    #[test]
    fn entries_flag_plain_http_to_other_machines() {
        let dir = tempdir();
        let (m, _) = manager(&dir);
        assert!(!m.entries()[0].insecure_transport, "built-in loopback");
        let lm = m.add("lmStudio", None, None, None, false).unwrap();
        assert!(!lm.insecure_transport, "http://localhost");
        let lan = m
            .update(
                &lm.info.id,
                None,
                Some("http://192.168.1.20:1234/v1".into()),
                true,
            )
            .unwrap();
        assert!(lan.insecure_transport);
        assert!(m.entries().iter().any(|e| e.insecure_transport));
        let json = serde_json::to_value(&lan).unwrap();
        assert_eq!(json["insecureTransport"], true);
        let back = m
            .update(
                &lm.info.id,
                None,
                Some("http://127.0.0.1:1234/v1".into()),
                false,
            )
            .unwrap();
        assert!(!back.insecure_transport);
        let https = m
            .add(
                "custom",
                None,
                Some("https://llm.example.com/v1".into()),
                None,
                true,
            )
            .unwrap();
        assert!(!https.insecure_transport);
    }

    #[test]
    fn keys_are_not_sent_over_plain_http_to_other_machines() {
        let dir = tempdir();
        let (m, _) = manager(&dir);
        let lan = Some("http://192.168.1.20:8000/v1".to_owned());
        let err = m
            .add("custom", None, lan.clone(), Some("k".into()), true)
            .unwrap_err();
        assert!(err.to_string().contains("https"), "{err}");
        let id = m.add("custom", None, lan, None, true).unwrap().info.id;
        assert!(m.set_api_key(&id, "k").is_err());
        // Loopback http is fine.
        assert!(m
            .add(
                "custom",
                None,
                Some("http://127.0.0.1:8000/v1".into()),
                Some("k".into()),
                false
            )
            .is_ok());
    }

    #[test]
    fn unloadable_entries_survive_later_writes() {
        let dir = tempdir();
        std::fs::write(
            dir.join(CONFIG_FILE),
            r#"{"version":1,"providers":[
                {"id":"bad-url","preset":"openai","baseUrl":"http://insecure.example.com/v1"},
                {"oops":true}
            ]}"#,
        )
        .unwrap();
        let (m, warnings) = manager(&dir);
        assert_eq!(warnings.len(), 2, "{warnings:?}");
        m.add("lmStudio", None, None, None, false).unwrap();
        let text = std::fs::read_to_string(dir.join(CONFIG_FILE)).unwrap();
        assert!(text.contains("bad-url"), "{text}");
        assert!(text.contains("oops"), "{text}");
        assert!(text.contains("lmStudio"), "{text}");
    }

    #[test]
    fn newer_config_version_is_never_overwritten() {
        let dir = tempdir();
        let original = r#"{"version":99,"providers":[]}"#;
        std::fs::write(dir.join(CONFIG_FILE), original).unwrap();
        let (m, warnings) = manager(&dir);
        assert_eq!(warnings.len(), 1);
        assert!(m.add("lmStudio", None, None, None, false).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join(CONFIG_FILE)).unwrap(),
            original
        );
    }

    #[test]
    fn only_ollama_entries_can_manage_models() {
        let dir = tempdir();
        let (m, _) = manager(&dir);
        let lm = m.add("lmStudio", None, None, None, true).unwrap();
        assert!(m.entries()[0].can_manage_models, "built-in Ollama");
        assert!(!lm.can_manage_models);
        let json = serde_json::to_value(&m.entries()[0]).unwrap();
        assert_eq!(json["canManageModels"], true);
        let ollama = m
            .add(
                "ollama",
                None,
                Some("http://127.0.0.1:1".into()),
                None,
                true,
            )
            .unwrap();
        assert!(ollama.can_manage_models);
    }

    #[test]
    fn builtin_ollama_can_be_renamed_and_repointed_and_survives_reload() {
        let dir = tempdir();
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        let (m, _) = ProviderManager::load(None, Some(&dir), secrets.clone());
        let other = m
            .add(
                "custom",
                None,
                Some("http://127.0.0.1:9000/v1".into()),
                None,
                true,
            )
            .unwrap();
        let updated = m
            .update(
                BUILTIN_OLLAMA_ID,
                Some("My Ollama".into()),
                Some("http://127.0.0.1:12345".into()),
                false,
            )
            .unwrap();
        assert_eq!(updated.info.name, "My Ollama");
        assert_eq!(updated.info.endpoint, "http://127.0.0.1:12345/");
        assert!(!updated.removable);
        assert!(m.remove(BUILTIN_OLLAMA_ID).is_err());
        assert_eq!(m.get(BUILTIN_OLLAMA_ID).unwrap().info().name, "My Ollama");

        let (reloaded, warnings) = ProviderManager::load(None, Some(&dir), secrets.clone());
        assert!(warnings.is_empty(), "{warnings:?}");
        let entries = reloaded.entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].info.id, BUILTIN_OLLAMA_ID);
        assert_eq!(entries[0].info.name, "My Ollama");
        assert_eq!(entries[0].info.endpoint, "http://127.0.0.1:12345/");
        assert_eq!(entries[1].info.id, other.info.id);

        // Clearing both fields returns to the defaults and drops the entry.
        let reset = reloaded
            .update(
                BUILTIN_OLLAMA_ID,
                Some(String::new()),
                Some(String::new()),
                false,
            )
            .unwrap();
        assert_eq!(reset.info.name, "Ollama");
        assert_eq!(reset.info.endpoint, "http://127.0.0.1:11434/");
        let file = std::fs::read_to_string(dir.join(CONFIG_FILE)).unwrap();
        assert!(!file.contains("\"id\": \"ollama\""), "{file}");
        assert!(file.contains(&other.info.id));
    }

    #[test]
    fn editing_a_user_provider_keeps_the_builtin_override() {
        let dir = tempdir();
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        let (m, _) = ProviderManager::load(None, Some(&dir), secrets.clone());
        m.update(BUILTIN_OLLAMA_ID, Some("Mine".into()), None, false)
            .unwrap();
        let id = m
            .add(
                "custom",
                None,
                Some("http://127.0.0.1:9000/v1".into()),
                None,
                true,
            )
            .unwrap()
            .info
            .id;
        m.remove(&id).unwrap();
        let (reloaded, _) = ProviderManager::load(None, Some(&dir), secrets);
        assert_eq!(reloaded.entries()[0].info.name, "Mine");
    }

    #[test]
    fn pointing_builtin_ollama_at_another_machine_needs_confirmation() {
        let dir = tempdir();
        let (m, _) = manager(&dir);
        let err = m
            .update(
                BUILTIN_OLLAMA_ID,
                None,
                Some("http://192.168.1.20:11434".into()),
                false,
            )
            .unwrap_err();
        assert_eq!(err.code(), "invalidRequest");
        assert_eq!(m.entries()[0].info.endpoint, "http://127.0.0.1:11434/");
        let ok = m
            .update(
                BUILTIN_OLLAMA_ID,
                None,
                Some("http://192.168.1.20:11434".into()),
                true,
            )
            .unwrap();
        assert_eq!(ok.info.kind, ProviderKind::Remote);
        assert!(m
            .update(BUILTIN_OLLAMA_ID, None, Some("not a url".into()), true)
            .is_err());
    }

    #[test]
    fn env_override_wins_over_a_saved_url_and_blocks_url_edits() {
        let dir = tempdir();
        let secrets: Arc<dyn SecretStore> = Arc::new(MemoryStore::default());
        let (m, _) = ProviderManager::load(None, Some(&dir), secrets.clone());
        m.update(
            BUILTIN_OLLAMA_ID,
            None,
            Some("http://127.0.0.1:2222".into()),
            false,
        )
        .unwrap();

        let (env, warnings) =
            ProviderManager::load(Some("http://127.0.0.1:3333"), Some(&dir), secrets);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(env.entries()[0].info.endpoint, "http://127.0.0.1:3333/");
        let err = env
            .update(
                BUILTIN_OLLAMA_ID,
                None,
                Some("http://127.0.0.1:4444".into()),
                false,
            )
            .unwrap_err();
        assert_eq!(err.code(), "invalidRequest");
        assert!(err.to_string().contains("SKY_OLLAMA_URL"));
        // Sending back the URL that is shown, or only a name, is fine.
        let ok = env
            .update(
                BUILTIN_OLLAMA_ID,
                Some("Named".into()),
                Some("http://127.0.0.1:3333/".into()),
                false,
            )
            .unwrap();
        assert_eq!(ok.info.name, "Named");
        assert_eq!(ok.info.endpoint, "http://127.0.0.1:3333/");
        // The saved URL was not lost by the environment override.
        let file = std::fs::read_to_string(dir.join(CONFIG_FILE)).unwrap();
        assert!(file.contains("2222"), "{file}");
        assert!(env.entries()[0].endpoint_locked);
        assert!(!env.entries().iter().skip(1).any(|e| e.endpoint_locked));
        let json = serde_json::to_value(&env.entries()[0]).unwrap();
        assert_eq!(json["endpointLocked"], true);
        // An empty URL clears the saved override even while the variable is set.
        let cleared = env
            .update(BUILTIN_OLLAMA_ID, None, Some(String::new()), false)
            .unwrap();
        assert_eq!(cleared.info.endpoint, "http://127.0.0.1:3333/");
        assert!(cleared.endpoint_locked);
        let file = std::fs::read_to_string(dir.join(CONFIG_FILE)).unwrap();
        assert!(!file.contains("2222"), "{file}");
        // Without the variable the entry is not locked and the default shows.
        let (plain, _) = manager(&dir);
        assert!(!plain.entries()[0].endpoint_locked);
        assert_eq!(plain.entries()[0].info.endpoint, "http://127.0.0.1:11434/");
    }

    #[test]
    fn unusable_saved_builtin_settings_are_ignored_but_kept() {
        let dir = tempdir();
        std::fs::write(
            dir.join(CONFIG_FILE),
            r#"{"version":1,"providers":[{"id":"ollama","preset":"ollama","name":"X","baseUrl":"ftp://nope"}]}"#,
        )
        .unwrap();
        let (m, warnings) = manager(&dir);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert_eq!(m.entries()[0].info.endpoint, "http://127.0.0.1:11434/");
        m.update(BUILTIN_OLLAMA_ID, Some("Y".into()), None, false)
            .unwrap();
        let file = std::fs::read_to_string(dir.join(CONFIG_FILE)).unwrap();
        assert!(
            file.contains("ftp://nope"),
            "bad entry must survive: {file}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn config_file_is_private_to_the_owner() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir();
        let (m, _) = manager(&dir);
        m.add(
            "anthropic",
            None,
            None,
            Some(concat!("sk", "-ant-xyz").into()),
            true,
        )
        .unwrap();
        let mode = std::fs::metadata(dir.join(CONFIG_FILE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }
}
