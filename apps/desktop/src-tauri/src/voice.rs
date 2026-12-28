//! Voice input in the app: dictation by click or by holding a key (V6-4).
//!
//! The engine lives in `sky-voice` ([`Dictation`]); this module connects it to the app:
//!
//! * events go to the frontend on the bus, namespace `voice` (`voice.state`, `voice.level`,
//!   `voice.partial`, `voice.transcript`, `voice.noSpeech`, `voice.timeout`, `voice.autoStopped`,
//!   `voice.error`). The transcript is delivered, never inserted: what happens to the user's draft
//!   is decided in the UI;
//! * the push-to-talk key is a global shortcut that reports press and release. It is only
//!   registered while voice input is enabled. A key that is taken (another application, an input
//!   method switcher, a session that forbids global grabs) is reported with a suggestion, never
//!   silently dropped;
//! * models are loaded on the first recording and released after [`IDLE_UNLOAD`] without one.
//!   Without the models folder filled the status lists what is missing; the settings offer the
//!   download ([`crate::speech_model`]).
//!
//! Builds without the Cargo feature `voice` have no recognizer: the status says so and recordings
//! fail with a clear message. Everything else (settings, key handling, events) is the same.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde::Serialize;
use sky_permissions::{Capability, Evaluation, Request, Scope};
use sky_store::{VoiceLanguage, VoiceSettings};
use sky_voice::dictation::{Dictation, DictationConfig, DictationState, EventSink, VoiceEvent};
use sky_voice::ptt_key::{PttKey, DEFAULT_RELEASE_GRACE};
use sky_voice::types::Language;
use sky_voice::VoiceError;
use tauri::{AppHandle, Manager};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::events::{EmitSkyEvent, Namespace, Topic};
use crate::features::dot::Microphone;
use crate::speech_model::{ModelStatus, SpeechModel};
use crate::state::AppState;

/// Models are released after this long without a recording (they take about 1.2 GiB).
pub const IDLE_UNLOAD: Duration = Duration::from_secs(300);
/// How often the idle check runs.
const IDLE_TICK: Duration = Duration::from_secs(30);
/// Environment variable that points at the models folder (otherwise `<data dir>/voice-models`).
pub const MODELS_ENV: &str = "SKY_VOICE_MODEL_DIR";

/// Keys offered when the chosen one is taken, best first. None of them is Sky's own toggle key.
const SUGGESTIONS: [&str; 4] = ["Control+Alt+Space", "Control+Alt+V", "Alt+F9", "F9"];

/// Whether this build can recognise speech (Cargo feature `voice`).
pub const AVAILABLE: bool = cfg!(feature = "voice");

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// State of the push-to-talk key, as shown in the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyStatus {
    /// The accelerator in the settings.
    pub accelerator: String,
    /// The system accepted it: holding the key records.
    pub registered: bool,
    /// Why it is not registered (only set when voice input is on).
    pub problem: Option<String>,
    /// Registered, but likely to clash with something (an input method switcher).
    pub warning: Option<String>,
    /// A free key to use instead, set together with `problem`.
    pub suggestion: Option<String>,
}

/// What `voice_status` returns.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    /// This build contains the recognizer.
    pub available: bool,
    /// Model files that are not in the models folder (names only).
    pub models_missing: Vec<String>,
    pub enabled: bool,
    /// The models are in memory.
    pub loaded: bool,
    pub state: DictationState,
    pub hotkey: HotkeyStatus,
}

/// What `voice_check_hotkey` returns.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HotkeyCheck {
    pub ok: bool,
    pub problem: Option<String>,
    pub warning: Option<String>,
    pub suggestion: Option<String>,
}

struct Inner {
    settings: VoiceSettings,
    hotkey: HotkeyStatus,
    /// The accelerator that is registered with the system for push-to-talk, if any.
    registered: Option<String>,
}

/// The loaded voice models, for the resource display.
#[derive(Debug, Clone, Copy)]
pub struct LoadedVoice {
    /// They live inside Sky's process, so their size is how much it has grown since they were
    /// loaded. `None` if the memory from before is unknown.
    pub ram_bytes: Option<u64>,
    pub in_use: bool,
    pub idle_for: Duration,
}

/// Memory of Sky's own process, without its child processes.
fn own_memory() -> Option<u64> {
    sky_resources::procmem::sample(std::process::id()).map(|m| m.pss_kb * 1024)
}

pub struct VoiceState {
    dictation: Arc<Dictation>,
    key: Arc<PttKey>,
    models_dir: Option<PathBuf>,
    last_activity: Arc<Mutex<Instant>>,
    /// Memory of Sky's process right before the models were loaded; 0 if it could not be read.
    before_load: Arc<AtomicU64>,
    inner: Mutex<Inner>,
}

/// Where the model files are expected.
pub fn models_dir(data_dir: Option<&Path>, env: Option<std::ffi::OsString>) -> Option<PathBuf> {
    env.filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| data_dir.map(|d| d.join("voice-models")))
}

fn language(l: VoiceLanguage) -> Language {
    match l {
        VoiceLanguage::Auto => Language::Auto,
        VoiceLanguage::German => Language::German,
        VoiceLanguage::English => Language::English,
    }
}

/// What the Dot must show after `event`: `Some(Some(_))` the microphone is open, `Some(None)` it
/// is closed, `None` the event says nothing about it.
fn microphone_after(event: &VoiceEvent) -> Option<Option<Microphone>> {
    match event {
        VoiceEvent::State { state, .. } => {
            Some((*state == DictationState::Listening).then_some(Microphone::Listening))
        }
        // An error alone does not close the microphone (a recognizer can fail while a recording
        // goes on). When it does, a state event follows.
        _ => None,
    }
}

/// Bus topic of a dictation event.
fn bus_topic(event: &VoiceEvent) -> Topic {
    let name = match event {
        VoiceEvent::State { .. } => "state",
        VoiceEvent::Level { .. } => "level",
        VoiceEvent::Partial { .. } => "partial",
        VoiceEvent::Transcript { .. } => "transcript",
        VoiceEvent::NoSpeech => "noSpeech",
        VoiceEvent::Timeout => "timeout",
        VoiceEvent::AutoStopped => "autoStopped",
        VoiceEvent::Error { .. } => "error",
    };
    Topic::new(Namespace::Voice, name)
}

/// The text shown to the user for a failed start. Details go to the log; they can contain device
/// names and paths.
pub fn user_message(error: &VoiceError) -> String {
    match error {
        VoiceError::Model(_) => {
            "The voice models are missing or damaged. See Settings, Voice, for what to install."
                .into()
        }
        VoiceError::Audio(_) => {
            "No microphone could be opened. Check that one is connected and that Sky may use it."
                .into()
        }
        VoiceError::NotAllowed(why) => why.clone(),
        VoiceError::Unsupported(_) => "This build of Sky has no voice input.".into(),
        _ => "Voice input could not start.".into(),
    }
}

/// The text shown for an error of the running engine. The engine's own text goes to the log only;
/// it can contain device names and paths.
fn running_error(detail: &str) -> &'static str {
    tracing::warn!("voice input failed while running: {detail}");
    if detail.starts_with("microphone:") {
        "The microphone stopped working. Check that it is still connected."
    } else {
        "The speech could not be recognised. Try again."
    }
}

/// Whether the microphone may open now. A click or a held key is the user's own request, so an
/// undecided permission is no obstacle; a refusal, the emergency stop and voice input being
/// switched off are.
fn microphone_permit(state: &AppState, enabled: bool) -> Result<(), VoiceError> {
    let refuse = |why: &str| Err(VoiceError::NotAllowed(why.into()));
    if state.stop.is_triggered() || state.permissions.is_stopped() {
        return refuse("Sky is stopped. Resume it to use voice input.");
    }
    if !enabled {
        return refuse("Voice input is off; turn it on in the settings.");
    }
    let microphone = Request::new(
        Capability::AudioRecord,
        Scope::Other("microphone".to_owned()),
    )
    .source("Voice input");
    match state.permissions.evaluate(&microphone) {
        Evaluation::Deny(_) => {
            refuse("The microphone is blocked in Settings, Permissions. Allow it there first.")
        }
        Evaluation::Allow(_) | Evaluation::Ask => Ok(()),
    }
}

#[cfg(feature = "voice")]
fn parts_factory(models: Option<PathBuf>) -> sky_voice::dictation::PartsFactory {
    Box::new(move || {
        let dir = models
            .as_deref()
            .ok_or_else(|| VoiceError::Model("no models folder".into()))?;
        let threads = std::thread::available_parallelism()
            .map_or(2, |n| n.get().min(4))
            .try_into()
            .unwrap_or(2);
        sky_voice::local::parts(dir, threads)
    })
}

#[cfg(not(feature = "voice"))]
fn parts_factory(_models: Option<PathBuf>) -> sky_voice::dictation::PartsFactory {
    Box::new(|| {
        Err(VoiceError::Unsupported(
            "built without the voice feature".into(),
        ))
    })
}

impl VoiceState {
    /// Builds the controller. Nothing is loaded and no key is registered yet.
    pub fn new(app: &AppHandle, settings: VoiceSettings, models: Option<PathBuf>) -> Self {
        let last_activity = Arc::new(Mutex::new(Instant::now()));
        let sink: EventSink = {
            let app = app.clone();
            let activity = last_activity.clone();
            Arc::new(move |event: VoiceEvent| {
                *lock(&activity) = Instant::now();
                // The Dot shows the microphone from here, not from the webview (R-28).
                if let Some(microphone) = microphone_after(&event) {
                    crate::features::dot::set_microphone(&app, microphone);
                }
                if let Err(e) = app.emit_sky_event(bus_topic(&event), &event) {
                    tracing::warn!("could not send a voice event: {e}");
                }
            })
        };
        let engine_sink: EventSink = {
            let sink = sink.clone();
            Arc::new(move |event| {
                sink(match event {
                    VoiceEvent::Error { message } => VoiceEvent::Error {
                        message: running_error(&message).to_owned(),
                    },
                    other => other,
                })
            })
        };
        let permit = {
            let app = app.clone();
            Box::new(move || {
                let enabled = app.state::<VoiceState>().is_enabled();
                microphone_permit(&app.state::<AppState>(), enabled)
            })
        };
        let before_load = Arc::new(AtomicU64::new(0));
        let load = parts_factory(models.clone());
        let factory = {
            let (before, activity) = (before_load.clone(), last_activity.clone());
            Box::new(move || {
                before.store(own_memory().unwrap_or(0), Ordering::Relaxed);
                *lock(&activity) = Instant::now();
                load()
            })
        };
        let dictation = Arc::new(Dictation::new(
            factory,
            permit,
            engine_sink,
            DictationConfig {
                language: language(settings.language),
                ..DictationConfig::default()
            },
        ));
        let key = {
            let (down, up) = (dictation.clone(), dictation.clone());
            Arc::new(PttKey::new(
                move || {
                    if let Err(e) = down.key_down() {
                        tracing::warn!("push-to-talk could not start: {e}");
                        sink(VoiceEvent::Error {
                            message: user_message(&e),
                        });
                    }
                },
                move || up.key_up(),
                DEFAULT_RELEASE_GRACE,
            ))
        };
        Self {
            dictation,
            key,
            models_dir: models,
            last_activity,
            before_load,
            inner: Mutex::new(Inner {
                hotkey: HotkeyStatus {
                    accelerator: settings.ptt_hotkey.clone(),
                    ..HotkeyStatus::default()
                },
                settings,
                registered: None,
            }),
        }
    }

    pub fn status(&self) -> VoiceStatus {
        let d = self.dictation.status();
        let g = lock(&self.inner);
        VoiceStatus {
            available: AVAILABLE,
            models_missing: self.models_dir.as_deref().map_or_else(
                || vec!["(no models folder)".to_owned()],
                sky_voice::local::missing_files,
            ),
            enabled: g.settings.enabled,
            loaded: d.loaded,
            state: d.state,
            hotkey: g.hotkey.clone(),
        }
    }

    /// Click: starts a recording or ends the running click recording. Blocks while models load.
    pub fn toggle(&self) -> Result<(), VoiceError> {
        self.dictation.toggle()
    }

    pub fn cancel(&self) {
        self.dictation.cancel();
    }

    /// Ends a recording that is no longer allowed, for example after the microphone was refused in
    /// the permission settings.
    pub fn enforce_permit(app: &AppHandle) {
        if let Some(voice) = app.try_state::<VoiceState>() {
            if microphone_permit(&app.state::<AppState>(), voice.is_enabled()).is_err() {
                voice.cancel();
            }
        }
    }

    /// Lets go of the model files, before they are replaced or deleted. A running recording is
    /// thrown away. May block briefly.
    pub fn unload(&self) {
        self.dictation.unload();
    }

    /// The models in memory, if any.
    pub fn loaded(&self) -> Option<LoadedVoice> {
        let status = self.dictation.status();
        let before = self.before_load.load(Ordering::Relaxed);
        status.loaded.then(|| LoadedVoice {
            ram_bytes: own_memory()
                .filter(|_| before > 0)
                .map(|now| now.saturating_sub(before)),
            in_use: status.state != DictationState::Idle,
            idle_for: lock(&self.last_activity).elapsed(),
        })
    }

    /// Lets go of the models unless they are needed right now. Returns whether they are gone.
    pub fn unload_if_unused(&self) -> bool {
        self.dictation.unload_if_unused()
    }

    pub fn is_enabled(&self) -> bool {
        lock(&self.inner).settings.enabled
    }

    /// Releases the models when no recording happened for [`IDLE_UNLOAD`].
    fn unload_if_idle(&self, now: Instant) {
        let status = self.dictation.status();
        let idle_for = now.saturating_duration_since(*lock(&self.last_activity));
        if status.loaded && idle_for >= IDLE_UNLOAD && self.dictation.unload_if_unused() {
            tracing::info!(
                "released the voice models after {} s idle",
                idle_for.as_secs()
            );
        }
    }
}

/// Starts the idle check. The thread ends with the process.
pub fn start_idle_unloading(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(IDLE_TICK);
        if let Some(voice) = app.try_state::<VoiceState>() {
            voice.unload_if_idle(Instant::now());
        }
    });
}

// --- the push-to-talk key ---------------------------------------------------------------

/// Whether two accelerators name the same key combination. Unparsable ones are never equal.
pub fn same_shortcut(a: &str, b: &str) -> bool {
    match (a.parse::<Shortcut>(), b.parse::<Shortcut>()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// A hint when `accelerator` is Ctrl+Space and the session runs an input method that usually owns
/// that combination. `env` looks up an environment variable.
pub fn input_method_warning(
    accelerator: &str,
    env: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    if !same_shortcut(accelerator, "Control+Space") {
        return None;
    }
    let uses_im = ["GTK_IM_MODULE", "QT_IM_MODULE", "XMODIFIERS"]
        .iter()
        .filter_map(|v| env(v))
        .map(|v| v.to_lowercase())
        .any(|v| v.contains("ibus") || v.contains("fcitx"));
    uses_im.then(|| {
        "Input methods such as IBus or Fcitx often use Ctrl+Space to switch layouts; \
         if holding the key does nothing, choose another key."
            .to_owned()
    })
}

/// The first suggestion that is not `taken` and for which `is_free` says yes.
pub fn pick_suggestion(
    candidates: &[&str],
    taken: &[&str],
    is_free: impl Fn(&str) -> bool,
) -> Option<String> {
    candidates
        .iter()
        .find(|c| !taken.iter().any(|t| same_shortcut(c, t)) && is_free(c))
        .map(|c| (*c).to_owned())
}

/// Tries to grab `accelerator` and lets go again. True when the system accepted it.
fn probe(app: &AppHandle, accelerator: &str) -> bool {
    let shortcuts = app.global_shortcut();
    if shortcuts.is_registered(accelerator) {
        return false;
    }
    if shortcuts.on_shortcut(accelerator, |_, _, _| {}).is_err() {
        return false;
    }
    if let Err(e) = shortcuts.unregister(accelerator) {
        tracing::warn!("could not release the probe for {accelerator}: {e}");
    }
    true
}

/// Checks a push-to-talk key without keeping it: syntax, Sky's own toggle key, and whether the
/// system hands it out.
pub fn check_hotkey(app: &AppHandle, accelerator: &str) -> HotkeyCheck {
    let toggle = app.state::<AppState>().active_hotkey();
    let current = app
        .try_state::<VoiceState>()
        .and_then(|v| lock(&v.inner).registered.clone());
    let own = current
        .as_deref()
        .is_some_and(|c| same_shortcut(c, accelerator));

    let problem = if let Err(e) = crate::settings::check_accelerator(accelerator) {
        Some(e)
    } else if same_shortcut(accelerator, &toggle) {
        Some("That is the key that shows and hides Sky.".to_owned())
    } else if !own && !probe(app, accelerator) {
        Some(
            "The system does not hand out this key: another application uses it, or this \
             session does not allow global keys (Wayland)."
                .to_owned(),
        )
    } else {
        None
    };
    let suggestion = problem.as_ref().and_then(|_| {
        let taken = [toggle.as_str(), accelerator];
        pick_suggestion(&SUGGESTIONS, &taken, |c| {
            current.as_deref().is_some_and(|cur| same_shortcut(cur, c)) || probe(app, c)
        })
    });
    HotkeyCheck {
        ok: problem.is_none(),
        warning: problem
            .is_none()
            .then(|| input_method_warning(accelerator, |v| std::env::var(v).ok()))
            .flatten(),
        problem,
        suggestion,
    }
}

fn register_ptt(app: &AppHandle, accelerator: &str, key: Arc<PttKey>) -> Result<(), String> {
    app.global_shortcut()
        .on_shortcut(accelerator, move |_app, _shortcut, event| {
            match event.state {
                ShortcutState::Pressed => key.press(),
                ShortcutState::Released => key.release(),
            }
        })
        .map_err(|e| e.to_string())
}

/// Brings the running app in line with the stored voice settings: language, models and the
/// push-to-talk key. A key that cannot be registered is not an error of the settings change; it is
/// reported in [`VoiceStatus::hotkey`]. May block briefly (unloading joins the engine threads).
pub fn apply_settings(app: &AppHandle, settings: &VoiceSettings) {
    let Some(voice) = app.try_state::<VoiceState>() else {
        return;
    };
    voice.dictation.set_language(language(settings.language));

    let wanted = settings.enabled.then(|| settings.ptt_hotkey.clone());
    let previous = lock(&voice.inner).registered.clone();
    if previous != wanted {
        if let Some(old) = &previous {
            if let Err(e) = app.global_shortcut().unregister(old.as_str()) {
                tracing::warn!("could not unregister the push-to-talk key {old}: {e}");
            }
        }
        lock(&voice.inner).registered = None;
    }

    let mut status = HotkeyStatus {
        accelerator: settings.ptt_hotkey.clone(),
        ..HotkeyStatus::default()
    };
    let mut registered = None;
    if wanted.is_none() {
        // Off: nothing listens, nothing stays in memory. Withdraw the permission first, so that a
        // recording whose models are still loading does not start afterwards.
        lock(&voice.inner).settings.enabled = false;
        voice.dictation.unload();
    } else if previous == wanted {
        registered = previous;
        status.registered = true;
    } else {
        let check = check_hotkey(app, &settings.ptt_hotkey);
        if check.ok {
            match register_ptt(app, &settings.ptt_hotkey, voice.key.clone()) {
                Ok(()) => {
                    status.registered = true;
                    status.warning = check.warning;
                    registered = wanted;
                }
                Err(e) => {
                    tracing::warn!(
                        "push-to-talk key {} not registered: {e}",
                        settings.ptt_hotkey
                    );
                    status.problem = Some("The system refused this key.".into());
                    status.suggestion = check.suggestion;
                }
            }
        } else {
            status.problem = check.problem;
            status.suggestion = check.suggestion;
        }
    }
    if status.registered {
        status.warning = status
            .warning
            .or_else(|| input_method_warning(&settings.ptt_hotkey, |v| std::env::var(v).ok()));
    }
    let mut g = lock(&voice.inner);
    g.settings = settings.clone();
    g.registered = registered;
    g.hotkey = status;
}

/// Creates the state and applies the stored settings. Called once from the feature's setup.
pub fn setup(app: &AppHandle) {
    let state = app.state::<AppState>();
    let settings = state.store.settings().map(|s| s.voice).unwrap_or_else(|e| {
        tracing::warn!("voice settings unreadable, using defaults: {e}");
        VoiceSettings::default()
    });
    let env = std::env::var_os(MODELS_ENV).filter(|v| !v.is_empty());
    // A folder the user named is theirs: Sky reads it, but does not download into it.
    let managed = env.is_none();
    let models = models_dir(state.data_dir.as_deref(), env);
    let listener = {
        let app = app.clone();
        Arc::new(move |status: &ModelStatus| {
            if let Err(e) = app.emit_sky_event(Topic::new(Namespace::Voice, "model"), status) {
                tracing::warn!("could not send the speech model status: {e}");
            }
        })
    };
    let model = SpeechModel::new(
        sky_assets::SPEECH_MODEL,
        models.clone().filter(|_| managed),
        listener,
    );
    model.end_with(&state.stop);
    app.manage(model);
    app.manage(VoiceState::new(app, settings.clone(), models));
    let handle = app.clone();
    state
        .stop
        .on_stop(move || handle.state::<VoiceState>().cancel())
        .keep();
    apply_settings(app, &settings);
    start_idle_unloading(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_key_is_recognised_under_different_spellings() {
        assert!(same_shortcut("Control+Space", "Ctrl+Space"));
        assert!(same_shortcut("Ctrl+Alt+V", "Alt+Control+V"));
        assert!(!same_shortcut("Control+Space", "Control+Shift+Space"));
        assert!(!same_shortcut("Control+Space", "nonsense"));
        assert!(!same_shortcut("nonsense", "nonsense"));
    }

    #[test]
    fn ctrl_space_with_an_input_method_gets_a_warning() {
        let ibus = |v: &str| (v == "GTK_IM_MODULE").then(|| "ibus".to_owned());
        let fcitx = |v: &str| (v == "XMODIFIERS").then(|| "@im=fcitx5".to_owned());
        let plain = |_: &str| None;
        assert!(input_method_warning("Control+Space", ibus).is_some());
        assert!(input_method_warning("Ctrl+Space", fcitx).is_some());
        assert!(input_method_warning("Control+Space", plain).is_none());
        assert!(
            input_method_warning("Control+Alt+Space", ibus).is_none(),
            "only Ctrl+Space clashes with layout switchers"
        );
    }

    #[test]
    fn suggestions_skip_taken_and_busy_keys() {
        let all_free = |_: &str| true;
        assert_eq!(
            pick_suggestion(&SUGGESTIONS, &["Control+Space"], all_free).as_deref(),
            Some("Control+Alt+Space")
        );
        assert_eq!(
            pick_suggestion(&SUGGESTIONS, &["Ctrl+Alt+Space"], all_free).as_deref(),
            Some("Control+Alt+V"),
            "another spelling of a taken key counts as taken"
        );
        assert_eq!(
            pick_suggestion(&SUGGESTIONS, &[], |c| c == "F9").as_deref(),
            Some("F9")
        );
        assert_eq!(pick_suggestion(&SUGGESTIONS, &[], |_| false), None);
    }

    #[test]
    fn every_suggestion_passes_the_accelerator_rules() {
        for s in SUGGESTIONS {
            crate::settings::check_accelerator(s).unwrap_or_else(|e| panic!("{s}: {e}"));
        }
        // The default toggle key is never suggested.
        assert!(!SUGGESTIONS
            .iter()
            .any(|s| same_shortcut(s, sky_store::DEFAULT_HOTKEY)));
    }

    #[test]
    fn the_models_folder_comes_from_the_environment_or_the_data_dir() {
        let data = Path::new("/data/sky");
        assert_eq!(
            models_dir(Some(data), None),
            Some(PathBuf::from("/data/sky/voice-models"))
        );
        assert_eq!(
            models_dir(Some(data), Some("/opt/models".into())),
            Some(PathBuf::from("/opt/models"))
        );
        assert_eq!(
            models_dir(Some(data), Some("".into())),
            Some(PathBuf::from("/data/sky/voice-models")),
            "an empty variable is no setting"
        );
        assert_eq!(models_dir(None, None), None);
    }

    #[test]
    fn the_dot_follows_the_microphone() {
        let state = |state| VoiceEvent::State { state };
        assert_eq!(
            microphone_after(&state(DictationState::Listening)),
            Some(Some(Microphone::Listening))
        );
        // Transcribing and idle: the microphone is closed.
        assert_eq!(
            microphone_after(&state(DictationState::Transcribing)),
            Some(None)
        );
        assert_eq!(microphone_after(&state(DictationState::Idle)), Some(None));
        // A recognizer error can arrive while the microphone stays open: the Dot must not hide it.
        assert_eq!(
            microphone_after(&VoiceEvent::Error {
                message: "x".into()
            }),
            None
        );
        // Levels, partial text and notices do not touch the Dot.
        assert_eq!(microphone_after(&VoiceEvent::Level { db: -20.0 }), None);
        assert_eq!(microphone_after(&VoiceEvent::NoSpeech), None);
    }

    #[test]
    fn the_microphone_obeys_the_stop_the_permission_and_the_setting() {
        use crate::permissions::{resume, trigger_emergency_stop};
        use sky_permissions::Mode;

        let s = AppState::new(
            None,
            None,
            None,
            Arc::new(crate::secrets::MemoryStore::default()),
        );
        let refused = |enabled| match microphone_permit(&s, enabled) {
            Err(VoiceError::NotAllowed(why)) => Some(why),
            Err(other) => panic!("{other}"),
            Ok(()) => None,
        };
        assert_eq!(refused(true), None, "the click or key press is the request");
        assert!(refused(false).unwrap().contains("off"));

        trigger_emergency_stop(&s);
        assert!(refused(true).unwrap().contains("stopped"));
        resume(&s);
        assert_eq!(refused(true), None);
        s.stop.trigger("hotkey");
        assert!(refused(true).is_some(), "also before the broker knows");
        s.stop.reset();

        let set = |mode| {
            s.permissions
                .set_policy(Capability::AudioRecord, Scope::Any, mode)
                .unwrap()
        };
        set(Mode::DenyAlways);
        assert!(refused(true).unwrap().contains("blocked"));
        set(Mode::AllowAlways);
        assert_eq!(refused(true), None);
    }

    #[test]
    fn engine_errors_reach_the_user_without_details() {
        for detail in [
            "microphone: audio: /dev/snd/pcmC0D0c busy",
            "speech recognition failed: /home/x/model.onnx",
        ] {
            let shown = running_error(detail);
            assert!(!shown.contains('/'), "{shown}");
        }
        assert_ne!(running_error("microphone: x"), running_error("other"));
    }

    #[test]
    fn events_use_the_voice_namespace_and_camel_case_topics() {
        let events = [
            VoiceEvent::State {
                state: DictationState::Idle,
            },
            VoiceEvent::Level { db: -30.0 },
            VoiceEvent::Partial { text: "a".into() },
            VoiceEvent::Transcript { text: "a".into() },
            VoiceEvent::NoSpeech,
            VoiceEvent::Timeout,
            VoiceEvent::AutoStopped,
            VoiceEvent::Error {
                message: "x".into(),
            },
        ];
        let topics: Vec<String> = events.iter().map(|e| bus_topic(e).to_string()).collect();
        assert_eq!(
            topics,
            [
                "voice.state",
                "voice.level",
                "voice.partial",
                "voice.transcript",
                "voice.noSpeech",
                "voice.timeout",
                "voice.autoStopped",
                "voice.error"
            ]
        );
    }

    #[test]
    fn user_messages_do_not_repeat_internal_details() {
        for e in [
            VoiceError::Model("/home/u/secret/path".into()),
            VoiceError::Audio("device 'Blue Yeti' lost".into()),
            VoiceError::Backend("x".into()),
        ] {
            let m = user_message(&e);
            assert!(!m.contains("/home") && !m.contains("Yeti"), "{m}");
        }
    }
}
