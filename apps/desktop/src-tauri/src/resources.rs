//! Dynamic resource management in the app (ADR 0021): the governor loop,
//! the reporter for local model servers, and the per-model plan that sets
//! the context window, GPU offload and `keep_alive` of local chats.
//!
//! The decisions live in `sky-resources`; this module only feeds them with
//! what the app knows (hardware, settings, which models Sky is using) and
//! carries out the results (events, unload requests).
//!
//! Plans are made without the memory of other loaded models (`held` is
//! zero), so the context window a model gets is stable for a given profile
//! and machine. The list of models reports that same window, so the chat's
//! context meter and its automatic compression match what the server is
//! asked for. Several loaded models together are kept inside the budgets by
//! the governor, which unloads the least recently used one.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use serde::Serialize;
use sky_hw::recommend::{Fit, KvType, ModelArch, ModelSpec};
use sky_hw::HardwareProfile;
use sky_providers::{
    is_loopback_endpoint, KeepAlive, ModelInfo, Provider, ProviderKind, RuntimeOptions,
};
use sky_resources::{
    ComponentReport, Limits, Notice, Profile, ResourceEvent, ResourceGovernor, ResourceReporter,
    Snapshot, SystemMemory, Usage,
};
use sky_store::{ResourceProfile, ResourceSettings};
use tauri::{AppHandle, Manager};

use crate::events::{EmitSkyEvent, Namespace, Topic};
use crate::state::AppState;
use crate::voice::{LoadedVoice, VoiceState};

/// How often the governor looks at memory. Reading `/proc` and asking the
/// local model server for its loaded models is cheap; nothing else runs.
const TICK: Duration = Duration::from_secs(30);
/// First tick soon after start so the settings panel has numbers.
const FIRST_TICK: Duration = Duration::from_secs(3);
/// Upper bound for one `/api/ps` call inside a tick.
const PS_TIMEOUT: Duration = Duration::from_secs(3);
const MIB: u64 = 1024 * 1024;

/// Use of one model by Sky.
#[derive(Debug, Clone, Copy)]
struct Activity {
    last_used: Instant,
    in_flight: u32,
}

type ModelKey = (String, String);

/// What Sky knows about one model: its spec and its trained context length
/// (from the architecture or the server's capabilities).
#[derive(Debug, Clone)]
pub struct Known {
    spec: ModelSpec,
    trained: Option<u32>,
}

/// Ollama's own default context window. Sky never asks for less unless the
/// model was trained for less: a smaller window than the server would pick
/// by itself is never an improvement for the user.
const SERVER_DEFAULT_CONTEXT: u32 = 4096;

pub struct ResourcesState {
    hardware: OnceLock<HardwareProfile>,
    /// Locked for a whole tick (a few seconds at most).
    governor: Mutex<ResourceGovernor>,
    /// The governor's limits, readable while a tick runs.
    limits: Mutex<Limits>,
    settings: Mutex<ResourceSettings>,
    activity: Arc<Mutex<HashMap<ModelKey, Activity>>>,
    /// Model shapes seen in model lists and details, by provider and model.
    specs: Mutex<HashMap<ModelKey, Known>>,
    last_snapshot: Mutex<Option<Snapshot>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Maps the stored settings to a `sky-resources` profile.
pub fn profile_of(settings: &ResourceSettings) -> Profile {
    match settings.profile {
        ResourceProfile::Eco => Profile::Eco,
        ResourceProfile::Balanced => Profile::Balanced,
        ResourceProfile::Performance => Profile::Performance,
        ResourceProfile::Custom => Profile::Custom {
            ram_budget_mb: settings.ram_budget_mib,
            vram_budget_mb: settings.vram_budget_mib,
            idle_unload_secs: settings.idle_unload_secs,
        },
    }
}

/// A hardware profile with nothing detected, used until detection is done:
/// `Profile::resolve` then assumes a small machine and says so.
fn unknown_hardware() -> HardwareProfile {
    HardwareProfile {
        os: std::env::consts::OS.to_owned(),
        arch: std::env::consts::ARCH.to_owned(),
        cpu: sky_hw::detect::parse_cpuinfo(""),
        ram_total_bytes: 0,
        ram_available_bytes: None,
        gpus: Vec::new(),
    }
}

impl ResourcesState {
    pub fn new(settings: ResourceSettings) -> Self {
        let limits = profile_of(&settings).resolve(&unknown_hardware());
        Self {
            hardware: OnceLock::new(),
            governor: Mutex::new(ResourceGovernor::new(limits.clone())),
            limits: Mutex::new(limits),
            settings: Mutex::new(settings),
            activity: Arc::new(Mutex::new(HashMap::new())),
            specs: Mutex::new(HashMap::new()),
            last_snapshot: Mutex::new(None),
        }
    }

    fn hardware(&self) -> Option<&HardwareProfile> {
        self.hardware.get()
    }

    /// Resolves the stored profile against the detected hardware.
    fn resolve(&self) -> Limits {
        let settings = *lock(&self.settings);
        let hw = self.hardware().cloned().unwrap_or_else(unknown_hardware);
        profile_of(&settings).resolve(&hw)
    }

    /// Called after the settings changed; takes effect at once for plans
    /// and at the next tick for the governor.
    pub fn apply_settings(&self, settings: ResourceSettings) {
        *lock(&self.settings) = settings;
        self.update_limits();
    }

    fn set_hardware(&self, hw: HardwareProfile) {
        let _ = self.hardware.set(hw);
        self.update_limits();
    }

    /// The governor picks the new limits up at its next tick, so a settings
    /// change never waits for a running tick.
    fn update_limits(&self) {
        *lock(&self.limits) = self.resolve();
    }

    fn limits(&self) -> Limits {
        lock(&self.limits).clone()
    }

    /// Remembers the shape of every listed model of a local provider.
    pub fn remember_models(&self, provider_id: &str, models: &[ModelInfo]) {
        let mut specs = lock(&self.specs);
        for m in models {
            let key = (provider_id.to_owned(), m.id.clone());
            match known_of(m) {
                Some(known) => specs.insert(key, known),
                // A model without a size (re-pulled, changed) is planned anew.
                None => specs.remove(&key),
            };
        }
    }

    fn known(&self, provider_id: &str, model: &str) -> Option<Known> {
        lock(&self.specs)
            .get(&(provider_id.to_owned(), model.to_owned()))
            .cloned()
    }

    /// The plan for a model under the current limits, or `None` before the
    /// hardware is known.
    pub fn plan(&self, known: &Known) -> Option<sky_resources::ModelPlan> {
        let hw = self.hardware()?;
        let limits = self.limits();
        let wanted = known.trained.unwrap_or(limits.context_cap);
        Some(sky_resources::profile::plan_model(
            &known.spec,
            wanted,
            &limits,
            hw,
            Usage::default(),
        ))
    }

    /// The context window and GPU layers Sky asks the server for, or `None`
    /// when Sky should leave both to the server: before the hardware is
    /// known, when installed RAM is unknown (plans would rest on a guess),
    /// and when the model fits nowhere.
    fn applied(&self, known: &Known) -> Option<(u32, Option<u32>)> {
        let plan = self.plan(known)?;
        if self.limits().ram_assumed || plan.fit == Fit::TooLarge {
            return None;
        }
        let trained = known.trained.unwrap_or(u32::MAX);
        let context = plan
            .context
            .max(SERVER_DEFAULT_CONTEXT.min(trained))
            .min(trained);
        // Layers are only set for a split. "CPU only" is sent only when a
        // GPU was detected but has no budget; without a detected GPU the
        // server may know better (detection does not cover every vendor).
        let gpus_known = self.hardware().is_some_and(|hw| !hw.gpus.is_empty());
        let gpu_layers = match plan.fit {
            Fit::Partial { .. } => plan.gpu_layers,
            Fit::Cpu if gpus_known => Some(0),
            _ => None,
        };
        Some((context, gpu_layers))
    }

    /// Options for a chat with a local model: the planned context window and
    /// GPU layers when a plan exists, and always the idle timeout.
    pub fn runtime_options(&self, provider_id: &str, model: &str) -> RuntimeOptions {
        let limits = self.limits();
        let keep_alive = Some(match limits.idle_unload {
            Some(d) => KeepAlive::Seconds(d.as_secs().max(1)),
            None => KeepAlive::Forever,
        });
        let applied = self
            .known(provider_id, model)
            .and_then(|k| self.applied(&k));
        RuntimeOptions {
            context: applied.map(|(c, _)| c),
            gpu_layers: applied.and_then(|(_, g)| g),
            keep_alive,
        }
    }

    /// Replaces the reported context window of local models by the window
    /// Sky will request, so the chat budgets with what the server gets.
    pub fn adjust_listing(&self, models: &mut [ModelInfo]) {
        for m in models {
            if let Some((context, _)) = known_of(m).and_then(|k| self.applied(&k)) {
                m.capabilities.context_window = Some(context);
            }
        }
    }

    /// Whether a chat with `model` is running.
    pub fn in_use(&self, provider_id: &str, model: &str) -> bool {
        lock(&self.activity)
            .get(&(provider_id.to_owned(), model.to_owned()))
            .is_some_and(|a| a.in_flight > 0)
    }

    /// Marks `model` as in use until the guard is dropped.
    pub fn begin_use(&self, provider_id: &str, model: &str) -> UseGuard {
        let key = (provider_id.to_owned(), model.to_owned());
        {
            let mut map = lock(&self.activity);
            let a = map.entry(key.clone()).or_insert(Activity {
                last_used: Instant::now(),
                in_flight: 0,
            });
            a.in_flight += 1;
            a.last_used = Instant::now();
        }
        UseGuard {
            activity: Arc::clone(&self.activity),
            key,
        }
    }

    pub fn status(&self) -> ResourceStatus {
        let limits = self.limits();
        ResourceStatus {
            hardware: self.hardware().map(HardwareDto::from),
            limits: LimitsDto::from(&limits),
            snapshot: lock(&self.last_snapshot).clone(),
        }
    }
}

/// Ends one use of a model: it counts as used until now.
pub struct UseGuard {
    activity: Arc<Mutex<HashMap<ModelKey, Activity>>>,
    key: ModelKey,
}

impl Drop for UseGuard {
    fn drop(&mut self) {
        if let Some(a) = lock(&self.activity).get_mut(&self.key) {
            a.in_flight = a.in_flight.saturating_sub(1);
            a.last_used = Instant::now();
        }
    }
}

/// The spec of `model`: from an earlier listing, otherwise from the
/// server's details (remembered for next time). `None` if neither works.
pub async fn spec_for(
    state: &ResourcesState,
    provider_id: &str,
    provider: &dyn Provider,
    model: &str,
) -> Option<Known> {
    if let Some(known) = state.known(provider_id, model) {
        return Some(known);
    }
    let details = provider.model_manager()?.details(model).await.ok()?;
    let known = known_of(&ModelInfo {
        id: details.id,
        display_name: model.to_owned(),
        size_bytes: details.size_bytes,
        family: details.family,
        parameter_size: details.parameter_size,
        quantization: details.quantization,
        capabilities: details.capabilities,
        architecture: details.architecture,
    })?;
    lock(&state.specs).insert((provider_id.to_owned(), model.to_owned()), known.clone());
    Some(known)
}

/// What a listing says about a model; `None` without a size.
pub fn known_of(m: &ModelInfo) -> Option<Known> {
    let spec = spec_of(m)?;
    let trained = spec
        .arch
        .map(|a| a.max_context)
        .or(m.capabilities.context_window);
    Some(Known { spec, trained })
}

/// Builds a model spec from a listing; `None` without a size.
fn spec_of(m: &ModelInfo) -> Option<ModelSpec> {
    let arch = m.architecture.map(|a| ModelArch {
        layers: a.layers,
        kv_heads: a.kv_heads,
        head_dim: a.head_dim,
        max_context: a.context_length,
    });
    ModelSpec::from_listing(
        m.size_bytes,
        m.parameter_size.as_deref(),
        m.quantization.as_deref(),
        arch,
    )
}

/// Whether Sky manages the memory of `provider`: servers on this machine
/// that can list and unload their models (Ollama). A server elsewhere on
/// the network has its own hardware, which Sky knows nothing about.
pub fn is_managed(provider: &dyn Provider) -> bool {
    let info = provider.info();
    info.kind == ProviderKind::Local
        && is_loopback_endpoint(&info.endpoint)
        && provider.model_manager().is_some()
}

// What the settings panel shows.

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceStatus {
    /// `None` while detection runs.
    pub hardware: Option<HardwareDto>,
    pub limits: LimitsDto,
    /// `None` until the first tick.
    pub snapshot: Option<Snapshot>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HardwareDto {
    pub os: String,
    pub arch: String,
    pub cpu_model: String,
    pub logical_cores: u32,
    pub ram_total_mib: u64,
    pub gpus: Vec<GpuDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GpuDto {
    pub name: String,
    pub vram_total_mib: Option<u64>,
    pub unified_memory: bool,
}

impl From<&HardwareProfile> for HardwareDto {
    fn from(hw: &HardwareProfile) -> Self {
        Self {
            os: hw.os.clone(),
            arch: hw.arch.clone(),
            cpu_model: hw.cpu.model.clone(),
            logical_cores: hw.cpu.logical_cores,
            ram_total_mib: hw.ram_total_bytes / MIB,
            gpus: hw
                .gpus
                .iter()
                .map(|g| GpuDto {
                    name: g.name.clone(),
                    vram_total_mib: g.vram_total_bytes.map(|b| b / MIB),
                    unified_memory: g.unified_memory,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LimitsDto {
    pub ram_budget_mib: u64,
    pub vram_budget_mib: u64,
    /// `None`: models stay loaded until memory is needed.
    pub idle_unload_secs: Option<u64>,
    pub max_loaded_models: u32,
    pub context_cap: u32,
    /// Budgets derive from an assumed amount of RAM.
    pub ram_assumed: bool,
}

impl From<&Limits> for LimitsDto {
    fn from(l: &Limits) -> Self {
        Self {
            ram_budget_mib: l.ram_budget / MIB,
            vram_budget_mib: l.vram_budget / MIB,
            idle_unload_secs: l.idle_unload.map(|d| d.as_secs()),
            max_loaded_models: l.max_loaded_models,
            context_cap: l.context_cap,
            ram_assumed: l.ram_assumed,
        }
    }
}

/// A model plan for the model manager.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanDto {
    /// `gpu`, `partial`, `cpu` or `tooLarge`.
    pub fit: &'static str,
    pub context: u32,
    pub gpu_layers: Option<u32>,
    pub estimated_mib: u64,
    /// The KV cache type the estimate assumes (the server's setting).
    pub kv: &'static str,
    /// The architecture was unknown; the estimate uses a size heuristic.
    pub heuristic: bool,
    pub notices: Vec<Notice>,
}

impl PlanDto {
    pub fn new(plan: &sky_resources::ModelPlan, known: &Known) -> Self {
        Self {
            fit: match plan.fit {
                Fit::Gpu => "gpu",
                Fit::Partial { .. } => "partial",
                Fit::Cpu => "cpu",
                Fit::TooLarge => "tooLarge",
            },
            context: plan.context,
            gpu_layers: plan.gpu_layers,
            estimated_mib: plan.estimate.total() / MIB,
            kv: match plan.kv {
                KvType::F16 => "f16",
                KvType::Q8_0 => "q8_0",
                KvType::Q4_0 => "q4_0",
            },
            heuristic: known.spec.arch.is_none(),
            notices: plan.notices.clone(),
        }
    }
}

// The reporter for local model servers.

/// Reports the models local servers hold in memory. Only models Sky used in
/// this session can be unloaded: models other programs loaded count towards
/// the totals but are never touched.
struct LocalModelReporter {
    app: AppHandle,
    activity: Arc<Mutex<HashMap<ModelKey, Activity>>>,
    /// Component id -> (provider id, model) from the last report.
    ids: Mutex<HashMap<String, ModelKey>>,
}

impl LocalModelReporter {
    fn providers(&self) -> Vec<(String, Arc<dyn Provider>)> {
        let state = self.app.state::<AppState>();
        let mut endpoints = Vec::new();
        let mut out = Vec::new();
        for entry in state.providers.entries() {
            let Ok(p) = state.providers.get(&entry.info.id) else {
                continue;
            };
            // Two entries for the same server would count its models twice.
            if is_managed(p.as_ref()) && !endpoints.contains(&entry.info.endpoint) {
                endpoints.push(entry.info.endpoint.clone());
                out.push((entry.info.id, p));
            }
        }
        out
    }
}

/// Memory of a loaded model. Ollama reports GPU memory even when it runs on
/// the processor only (seen with 0.40.24), so without a GPU all of it counts
/// as RAM.
fn model_usage(model: &sky_providers::LoadedModel, no_gpu: bool) -> Usage {
    let vram_bytes = if no_gpu { 0 } else { model.vram_bytes };
    Usage {
        ram_bytes: model.size_bytes.saturating_sub(vram_bytes),
        vram_bytes,
    }
}

impl ResourceReporter for LocalModelReporter {
    fn name(&self) -> &str {
        "models"
    }

    fn report(&self) -> Vec<ComponentReport> {
        let mut reports = Vec::new();
        let mut ids = HashMap::new();
        let no_gpu = sky_hw::detect::certainly_no_gpu();
        for (provider_id, provider) in self.providers() {
            let loaded = tauri::async_runtime::block_on(async {
                let manager = provider.model_manager()?;
                tokio::time::timeout(PS_TIMEOUT, manager.loaded())
                    .await
                    .ok()?
                    .ok()
            });
            let Some(loaded) = loaded else { continue };
            let mut activity = lock(&self.activity);
            // A model the server released (its own timeout, another program)
            // is no longer Sky's: if it is loaded again by someone else, Sky
            // must not unload it.
            activity.retain(|(p, model), a| {
                p != &provider_id || a.in_flight > 0 || loaded.iter().any(|m| &m.id == model)
            });
            for m in loaded {
                let key = (provider_id.clone(), m.id.clone());
                let used = activity.get(&key).copied();
                let id = format!("{provider_id}/{}", m.id);
                reports.push(ComponentReport {
                    id: id.clone(),
                    category: sky_resources::Category::Inference,
                    usage: model_usage(&m, no_gpu),
                    in_use: used.is_some_and(|a| a.in_flight > 0),
                    unloadable: used.is_some(),
                    idle_for: used.map(|a| a.last_used.elapsed()),
                });
                ids.insert(id, key);
            }
        }
        *lock(&self.ids) = ids;
        reports
    }

    fn unload(&self, component: &str) -> Result<(), String> {
        let (provider_id, model) = lock(&self.ids)
            .get(component)
            .cloned()
            .ok_or_else(|| format!("unknown model {component}"))?;
        // A chat may have started since the snapshot.
        if lock(&self.activity)
            .get(&(provider_id.clone(), model.clone()))
            .is_some_and(|a| a.in_flight > 0)
        {
            return Err(format!("{model} is answering a chat"));
        }
        let provider = self
            .app
            .state::<AppState>()
            .providers
            .get(&provider_id)
            .map_err(|e| e.to_string())?;
        tauri::async_runtime::block_on(async {
            let manager = provider
                .model_manager()
                .ok_or_else(|| "the provider cannot unload models".to_owned())?;
            tokio::time::timeout(PS_TIMEOUT * 5, manager.unload(&model))
                .await
                .map_err(|_| "the server did not answer in time".to_owned())?
                .map_err(|e| e.to_string())
        })?;
        // Forget the model: if another program loads it later, it is not
        // Sky's to unload.
        let key = (provider_id, model);
        let mut activity = lock(&self.activity);
        if activity.get(&key).is_some_and(|a| a.in_flight == 0) {
            activity.remove(&key);
        }
        Ok(())
    }
}

// The reporter for Sky itself.

const SPEECH: &str = "speech";

/// Reports Sky's own processes. The voice models live inside the main process, so their share is
/// taken out of `backend` and reported as a part of its own that can be unloaded.
struct SkyReporter {
    app: AppHandle,
    processes: sky_resources::procmem::SelfProcessReporter,
}

/// Moves the voice models' share from `backend` to a component of its own. The sum stays the same.
fn split_speech(reports: &mut Vec<ComponentReport>, voice: LoadedVoice) {
    let Some(backend) = reports.iter_mut().find(|r| r.id == "backend") else {
        return;
    };
    let ram_bytes = voice.ram_bytes.unwrap_or(0).min(backend.usage.ram_bytes);
    backend.usage.ram_bytes -= ram_bytes;
    reports.push(ComponentReport {
        id: SPEECH.into(),
        category: sky_resources::Category::SpeechToText,
        usage: Usage {
            ram_bytes,
            vram_bytes: 0,
        },
        in_use: voice.in_use,
        unloadable: true,
        idle_for: Some(voice.idle_for),
    });
}

impl ResourceReporter for SkyReporter {
    fn name(&self) -> &str {
        self.processes.name()
    }

    fn report(&self) -> Vec<ComponentReport> {
        let mut reports = self.processes.report();
        let voice = self.app.try_state::<VoiceState>().and_then(|v| v.loaded());
        if let Some(voice) = voice {
            split_speech(&mut reports, voice);
        }
        reports
    }

    fn unload(&self, component: &str) -> Result<(), String> {
        if component != SPEECH {
            return Err(format!("{component} cannot be unloaded"));
        }
        match self.app.try_state::<VoiceState>() {
            Some(voice) if !voice.unload_if_unused() => Err("a recording is running".into()),
            _ => Ok(()),
        }
    }
}

// The governor loop.

/// System memory now. macOS reports only the installed amount, so no RAM
/// pressure is evaluated there.
fn system_memory(hw: &HardwareProfile) -> SystemMemory {
    let (ram_total, ram_available) =
        sky_hw::detect::system_memory().unwrap_or((hw.ram_total_bytes, None));
    SystemMemory {
        ram_total,
        ram_available,
        vram_total: hw.best_gpu().and_then(|g| g.vram_total_bytes),
        // Asking the driver every tick is not cheap; free VRAM is unknown.
        vram_free: None,
    }
}

fn topic(event: &ResourceEvent) -> Topic {
    match event {
        ResourceEvent::Snapshot(_) => Topic::new(Namespace::Resources, "snapshot"),
        ResourceEvent::Warning { .. } => Topic::new(Namespace::Resources, "warning"),
        ResourceEvent::Unloaded { .. } => Topic::new(Namespace::Resources, "unloaded"),
        ResourceEvent::UnloadFailed { .. } => Topic::new(Namespace::Resources, "unloadFailed"),
    }
}

/// Detects the hardware, registers the reporters and runs the governor on
/// its own thread. The thread sleeps between ticks.
pub fn start(app: &AppHandle) -> std::io::Result<()> {
    let handle = app.clone();
    std::thread::Builder::new()
        .name("sky-resources".into())
        .spawn(move || run(&handle))?;
    Ok(())
}

/// Tells the window that planned context windows may have changed, so it
/// reads the model list again.
pub fn announce_limits(app: &AppHandle) {
    let topic = Topic::new(Namespace::Resources, "limitsChanged");
    if let Err(e) = app.emit_sky_event(topic, ()) {
        tracing::debug!("resource event not delivered: {e}");
    }
}

fn run(app: &AppHandle) {
    let state = app.state::<ResourcesState>();
    state.set_hardware(sky_hw::detect::detect());
    announce_limits(app);
    {
        let mut governor = lock(&state.governor);
        governor.register(Arc::new(SkyReporter {
            app: app.clone(),
            processes: sky_resources::procmem::SelfProcessReporter::current(),
        }));
        governor.register(Arc::new(LocalModelReporter {
            app: app.clone(),
            activity: Arc::clone(&state.activity),
            ids: Mutex::new(HashMap::new()),
        }));
    }
    std::thread::sleep(FIRST_TICK);
    loop {
        tick(app, &state);
        std::thread::sleep(TICK);
    }
}

fn tick(app: &AppHandle, state: &ResourcesState) {
    let Some(hw) = state.hardware() else { return };
    let system = system_memory(hw);
    let events = {
        let mut governor = lock(&state.governor);
        governor.set_limits(state.limits());
        governor.tick(system)
    };
    for event in events {
        match &event {
            ResourceEvent::Snapshot(s) => *lock(&state.last_snapshot) = Some(s.clone()),
            // Warnings are composed by the governor from numbers and component
            // names, never from user content.
            ResourceEvent::Warning { message, .. } => {
                tracing::warn!(warning = %message, "resource warning")
            }
            ResourceEvent::Unloaded {
                component, reason, ..
            } => tracing::info!(component, ?reason, "unloaded an idle or excess model"),
            ResourceEvent::UnloadFailed {
                component, error, ..
            } => tracing::warn!(component, error, "could not unload a model"),
        }
        if let Err(e) = app.emit_sky_event(topic(&event), &event) {
            tracing::debug!("resource event not delivered: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sky_providers::{ModelArchitecture, ModelCapabilities};

    fn settings(profile: ResourceProfile) -> ResourceSettings {
        ResourceSettings {
            profile,
            ram_budget_mib: None,
            vram_budget_mib: None,
            idle_unload_secs: None,
        }
    }

    fn cpu_machine(ram_gib: u64) -> HardwareProfile {
        HardwareProfile {
            ram_total_bytes: ram_gib << 30,
            ram_available_bytes: Some((ram_gib << 30) / 2),
            ..unknown_hardware()
        }
    }

    fn model(id: &str, context: u32) -> ModelInfo {
        ModelInfo {
            id: id.into(),
            display_name: id.into(),
            size_bytes: Some(2_000_000_000),
            family: None,
            parameter_size: Some("3.2B".into()),
            quantization: Some("Q4_K_M".into()),
            capabilities: ModelCapabilities {
                context_window: Some(context),
                ..ModelCapabilities::default()
            },
            architecture: Some(ModelArchitecture {
                layers: 28,
                kv_heads: 8,
                head_dim: 128,
                context_length: context,
            }),
        }
    }

    #[test]
    fn custom_settings_map_to_a_custom_profile() {
        let s = ResourceSettings {
            profile: ResourceProfile::Custom,
            ram_budget_mib: Some(4096),
            vram_budget_mib: None,
            idle_unload_secs: Some(0),
        };
        assert_eq!(
            profile_of(&s),
            Profile::Custom {
                ram_budget_mb: Some(4096),
                vram_budget_mb: None,
                idle_unload_secs: Some(0),
            }
        );
        assert_eq!(profile_of(&settings(ResourceProfile::Eco)), Profile::Eco);
    }

    fn backend(mib: u64) -> Vec<ComponentReport> {
        vec![ComponentReport {
            id: "backend".into(),
            category: sky_resources::Category::Backend,
            usage: Usage {
                ram_bytes: mib * MIB,
                vram_bytes: 0,
            },
            in_use: true,
            unloadable: false,
            idle_for: None,
        }]
    }

    #[test]
    fn voice_models_are_counted_once() {
        for (grown, speech) in [(Some(900), 900), (Some(5000), 1000), (None, 0)] {
            let mut reports = backend(1000);
            split_speech(
                &mut reports,
                LoadedVoice {
                    ram_bytes: grown.map(|m: u64| m * MIB),
                    in_use: false,
                    idle_for: Duration::from_secs(60),
                },
            );
            assert_eq!(reports[1].usage.ram_bytes, speech * MIB);
            let total: u64 = reports.iter().map(|r| r.usage.ram_bytes).sum();
            assert_eq!(total, 1000 * MIB);
        }
    }

    #[test]
    fn idle_voice_models_are_unloaded_but_never_during_a_recording() {
        let mut governor = ResourceGovernor::new(
            profile_of(&settings(ResourceProfile::Eco)).resolve(&cpu_machine(16)),
        );
        struct Fixed(bool);
        impl ResourceReporter for Fixed {
            fn name(&self) -> &str {
                "sky"
            }
            fn report(&self) -> Vec<ComponentReport> {
                let mut reports = backend(1000);
                split_speech(
                    &mut reports,
                    LoadedVoice {
                        ram_bytes: Some(900 * MIB),
                        in_use: self.0,
                        idle_for: Duration::from_secs(3600),
                    },
                );
                reports
            }
        }
        let system = SystemMemory {
            ram_total: 16 << 30,
            ram_available: Some(8 << 30),
            vram_total: None,
            vram_free: None,
        };
        governor.register(Arc::new(Fixed(true)));
        assert!(governor.evaluate(&governor.snapshot(system)).is_empty());
        governor.register(Arc::new(Fixed(false)));
        assert_eq!(governor.evaluate(&governor.snapshot(system)).len(), 1);
    }

    #[test]
    fn without_hardware_only_keep_alive_is_set() {
        let state = ResourcesState::new(settings(ResourceProfile::Balanced));
        state.remember_models("ollama", &[model("m", 131_072)]);
        let opts = state.runtime_options("ollama", "m");
        assert_eq!(opts.context, None);
        assert_eq!(opts.keep_alive, Some(KeepAlive::Seconds(600)));
    }

    #[test]
    fn listing_and_chat_use_the_same_context_window() {
        let state = ResourcesState::new(settings(ResourceProfile::Eco));
        state.set_hardware(cpu_machine(16));
        let mut listed = vec![model("m", 131_072)];
        state.remember_models("ollama", &listed);
        state.adjust_listing(&mut listed);
        let opts = state.runtime_options("ollama", "m");
        assert_eq!(listed[0].capabilities.context_window, opts.context);
        // Eco caps the window at 4096 tokens. No GPU was detected, so the
        // server decides where to run (detection misses some vendors).
        assert_eq!(opts.context, Some(4096));
        assert_eq!(opts.gpu_layers, None);
        assert_eq!(opts.keep_alive, Some(KeepAlive::Seconds(120)));
    }

    #[test]
    fn a_short_trained_window_is_never_raised() {
        let state = ResourcesState::new(settings(ResourceProfile::Performance));
        state.set_hardware(cpu_machine(64));
        let mut listed = vec![model("m", 2048)];
        state.remember_models("ollama", &listed);
        state.adjust_listing(&mut listed);
        assert_eq!(listed[0].capabilities.context_window, Some(2048));
        assert_eq!(state.runtime_options("ollama", "m").context, Some(2048));
    }

    #[test]
    fn settings_changes_apply_to_new_plans() {
        let state = ResourcesState::new(settings(ResourceProfile::Eco));
        state.set_hardware(cpu_machine(32));
        state.remember_models("ollama", &[model("m", 131_072)]);
        assert_eq!(state.runtime_options("ollama", "m").context, Some(4096));
        state.apply_settings(ResourceSettings {
            profile: ResourceProfile::Custom,
            ram_budget_mib: None,
            vram_budget_mib: None,
            idle_unload_secs: Some(0),
        });
        let opts = state.runtime_options("ollama", "m");
        assert_eq!(opts.context, Some(16_384));
        assert_eq!(opts.keep_alive, Some(KeepAlive::Forever));
    }

    #[test]
    fn use_guards_track_chats_in_flight() {
        let state = ResourcesState::new(settings(ResourceProfile::Balanced));
        let key = ("ollama".to_owned(), "m".to_owned());
        let a = state.begin_use("ollama", "m");
        let b = state.begin_use("ollama", "m");
        assert_eq!(lock(&state.activity)[&key].in_flight, 2);
        drop(a);
        drop(b);
        assert_eq!(lock(&state.activity)[&key].in_flight, 0);
    }

    #[test]
    fn without_a_gpu_all_model_memory_is_ram() {
        let model = sky_providers::LoadedModel {
            id: "m".into(),
            size_bytes: 600,
            vram_bytes: 236,
        };
        let usage = |no_gpu| {
            let u = model_usage(&model, no_gpu);
            (u.ram_bytes, u.vram_bytes)
        };
        assert_eq!(usage(true), (600, 0));
        assert_eq!(usage(false), (364, 236));
    }

    #[test]
    fn a_detected_gpu_without_budget_means_cpu_only() {
        let state = ResourcesState::new(settings(ResourceProfile::Eco));
        state.set_hardware(HardwareProfile {
            gpus: vec![sky_hw::detect::GpuInfo {
                vendor: sky_hw::detect::GpuVendor::Intel,
                name: "integrated".into(),
                vram_total_bytes: None,
                vram_free_bytes: None,
                unified_memory: false,
                bandwidth_gbps: None,
            }],
            ..cpu_machine(16)
        });
        state.remember_models("ollama", &[model("m", 8192)]);
        assert_eq!(state.runtime_options("ollama", "m").gpu_layers, Some(0));
    }

    #[test]
    fn unknown_ram_leaves_context_and_layers_to_the_server() {
        let state = ResourcesState::new(settings(ResourceProfile::Eco));
        state.set_hardware(unknown_hardware());
        let mut listed = vec![model("m", 131_072)];
        state.remember_models("ollama", &listed);
        state.adjust_listing(&mut listed);
        let opts = state.runtime_options("ollama", "m");
        assert_eq!((opts.context, opts.gpu_layers), (None, None));
        assert_eq!(listed[0].capabilities.context_window, Some(131_072));
    }

    #[test]
    fn a_model_that_fits_nowhere_is_left_to_the_server() {
        let state = ResourcesState::new(settings(ResourceProfile::Eco));
        state.set_hardware(cpu_machine(4));
        let mut huge = model("huge", 131_072);
        huge.size_bytes = Some(40 << 30);
        let mut listed = vec![huge];
        state.remember_models("ollama", &listed);
        state.adjust_listing(&mut listed);
        assert_eq!(state.runtime_options("ollama", "huge").context, None);
        assert_eq!(listed[0].capabilities.context_window, Some(131_072));
    }

    #[test]
    fn context_stays_within_the_trained_length_without_architecture() {
        let state = ResourcesState::new(settings(ResourceProfile::Performance));
        state.set_hardware(cpu_machine(64));
        let mut m = model("m", 8192);
        m.architecture = None;
        let mut listed = vec![m];
        state.remember_models("ollama", &listed);
        state.adjust_listing(&mut listed);
        assert_eq!(state.runtime_options("ollama", "m").context, Some(8192));
        assert_eq!(listed[0].capabilities.context_window, Some(8192));
    }

    #[test]
    fn small_plans_never_go_below_the_server_default() {
        // 4 GiB machine, Balanced: a 3B model's plan may shrink the window,
        // but Sky never asks for less than Ollama's own 4096.
        let state = ResourcesState::new(settings(ResourceProfile::Balanced));
        state.set_hardware(cpu_machine(4));
        let mut m = model("m", 131_072);
        m.size_bytes = Some(2_500_000_000);
        state.remember_models("ollama", &[m]);
        let context = state.runtime_options("ollama", "m").context;
        assert!(context.is_none() || context >= Some(4096), "{context:?}");
    }

    #[test]
    fn only_servers_on_this_machine_are_managed() {
        let local = sky_providers::ollama::OllamaProvider::new("http://127.0.0.1:11434").unwrap();
        let lan = sky_providers::ollama::OllamaProvider::new("http://192.168.1.20:11434").unwrap();
        assert!(is_managed(&local));
        assert!(!is_managed(&lan));
    }

    #[test]
    fn status_reports_limits_before_detection() {
        let state = ResourcesState::new(settings(ResourceProfile::Balanced));
        let status = state.status();
        assert!(status.hardware.is_none());
        assert!(status.limits.ram_assumed);
        assert!(status.snapshot.is_none());
    }
}
