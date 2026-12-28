//! Dictation: speech into a text field, started by a click or by holding a key.
//!
//! [`Dictation`] wraps the [`Engine`] in push-to-talk mode with voice commands switched off, so
//! every word ends up in the transcript. The host (the desktop shell) provides
//!
//! * a factory that builds the engine parts (microphone, VAD, recognizer) on first use, so that
//!   models are only loaded when the user actually dictates, and
//! * an event sink that forwards [`VoiceEvent`]s to the UI.
//!
//! Two ways to start, one recording at a time:
//!
//! * **Click**: [`Dictation::toggle`] starts, the next call stops and delivers the text.
//! * **Key**: [`Dictation::key_down`] starts, [`Dictation::key_up`] stops. Key presses are
//!   ignored while a click recording runs, and releasing a key never ends a click recording.
//!
//! Every recording ends by itself after [`DictationConfig::max_recording_ms`]: a click can be
//! forgotten, and the system can lose the release of a key.
//!
//! The host decides whether the microphone may open ([`Permit`]).
//!
//! The microphone is only open while a recording runs (the engine closes it shortly after the
//! key is released). The transcript is *delivered*, never inserted: what happens to the user's
//! draft is the UI's business.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::engine::{Engine, EngineConfig, EngineEvent, EngineHandle, EngineParts};
use crate::error::Result;
use crate::session::{Mode, State};
use crate::types::Language;

/// Builds the engine parts. Called once per load; it may take seconds (model loading).
pub type PartsFactory = Box<dyn Fn() -> Result<EngineParts> + Send + Sync>;

/// Receives everything the UI should know. Called from the pump thread: keep it short.
pub type EventSink = Arc<dyn Fn(VoiceEvent) + Send + Sync>;

/// Whether the microphone may open now. Asked before models are loaded and again right before the
/// recording starts, because loading takes seconds. It runs under the controller's lock: a host
/// that withdraws the permission first and calls [`Dictation::cancel`] second can be sure that no
/// recording survives. It must not call back into [`Dictation`].
pub type Permit = Box<dyn Fn() -> Result<()> + Send + Sync>;

/// What the UI is told. `kind` is the tag on the wire.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum VoiceEvent {
    /// Recording or processing state changed.
    State { state: DictationState },
    /// Input level in dBFS, about ten times per second while recording.
    Level { db: f32 },
    /// Live hypothesis of what was said so far.
    Partial { text: String },
    /// The final text of one recording. Never empty.
    Transcript { text: String },
    /// The recording contained no speech.
    NoSpeech,
    /// The recognizer took too long; nothing was transcribed.
    Timeout,
    /// The recording reached its maximum length and was stopped.
    AutoStopped,
    /// Something failed; the message is for the user.
    Error { message: String },
}

/// Coarse state for the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DictationState {
    /// Nothing happens; the microphone is closed.
    Idle,
    /// Recording.
    Listening,
    /// The recording ended, the text is being worked out.
    Transcribing,
}

/// How a recording was started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    Click,
    Key,
}

/// Tuning.
#[derive(Debug, Clone)]
pub struct DictationConfig {
    /// Language of the speech (`Auto` lets the recognizer decide).
    pub language: Language,
    /// A recording that is still running after this long is stopped.
    pub max_recording_ms: u64,
    /// Recognizer wait limit after the recording ended. Long, because giving up loses the text;
    /// the user can stop waiting at any time.
    pub final_timeout_ms: u64,
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self {
            language: Language::Auto,
            max_recording_ms: 120_000,
            final_timeout_ms: 30_000,
        }
    }
}

/// What [`Dictation::status`] reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    /// The models are in memory.
    pub loaded: bool,
    pub state: DictationState,
    /// How the running recording was started.
    pub source: Option<Source>,
}

/// A loaded engine. The pump thread owns the [`Engine`] itself (it is not `Sync`) and shuts it
/// down when it ends; everyone else talks to it through the handle.
struct Running {
    engine: EngineHandle,
    stop_pump: Arc<AtomicBool>,
    pump: Option<JoinHandle<()>>,
}

impl Running {
    /// Waits for the pump thread, which owns the engine: it shuts it down and closes the devices.
    fn shut_down(mut self) {
        self.stop_pump.store(true, Ordering::SeqCst);
        if let Some(p) = self.pump.take() {
            let _ = p.join();
        }
    }
}

struct Inner {
    running: Option<Running>,
    state: DictationState,
    source: Option<Source>,
    started: Option<Instant>,
    /// Bumped by every cancel, so that a start that is still loading models notices it.
    cancels: u64,
    /// Starts that are on their way: their models may be loaded, but the state still says idle.
    starting: u32,
    /// Number of the current recording; bumped by every start and cancel. The engine reports with
    /// a delay, and what it says about an earlier recording must not touch this one.
    recording: u64,
    config: DictationConfig,
}

/// Dictation controller. Cheap to share behind an `Arc`.
pub struct Dictation {
    factory: PartsFactory,
    permit: Permit,
    reporter: Arc<Reporter>,
    inner: Arc<Mutex<Inner>>,
}

/// Tells the UI about state changes. Several threads change the state; each calls
/// [`Reporter::state`] afterwards, and the last thing the UI hears is always the true state.
struct Reporter {
    sink: EventSink,
    reported: Mutex<DictationState>,
}

impl Reporter {
    fn state(&self, inner: &Mutex<Inner>) {
        let mut reported = self.reported.lock().unwrap_or_else(|e| e.into_inner());
        let state = lock(inner).state;
        if *reported != state {
            *reported = state;
            (self.sink)(VoiceEvent::State { state });
        }
    }
}

fn lock(m: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Dictation {
    /// Creates a controller. Nothing is loaded until the first recording starts.
    pub fn new(
        factory: PartsFactory,
        permit: Permit,
        sink: EventSink,
        config: DictationConfig,
    ) -> Self {
        Self {
            factory,
            permit,
            reporter: Arc::new(Reporter {
                sink,
                reported: Mutex::new(DictationState::Idle),
            }),
            inner: Arc::new(Mutex::new(Inner {
                running: None,
                state: DictationState::Idle,
                source: None,
                started: None,
                cancels: 0,
                starting: 0,
                recording: 0,
                config,
            })),
        }
    }

    /// Current state.
    pub fn status(&self) -> Status {
        let g = lock(&self.inner);
        Status {
            loaded: g.running.is_some(),
            state: g.state,
            source: g.source,
        }
    }

    /// Changes the language for the next recordings. A loaded engine is reconfigured.
    pub fn set_language(&self, language: Language) {
        let mut g = lock(&self.inner);
        g.config.language = language.clone();
        if let Some(r) = &g.running {
            r.engine.set_language(language);
        }
    }

    /// Click: starts a recording, or stops the click recording that is running.
    pub fn toggle(&self) -> Result<()> {
        let (active, source) = {
            let g = lock(&self.inner);
            (g.state == DictationState::Listening, g.source)
        };
        match (active, source) {
            (true, Some(Source::Click)) => {
                self.stop();
                Ok(())
            }
            (true, _) => Ok(()),
            (false, _) => self.start(Source::Click),
        }
    }

    /// Key pressed. Ignored while any recording or transcription runs.
    pub fn key_down(&self) -> Result<()> {
        if lock(&self.inner).state != DictationState::Idle {
            return Ok(());
        }
        self.start(Source::Key)
    }

    /// Key released. Only ends a recording that this key started.
    pub fn key_up(&self) {
        let key_recording = {
            let g = lock(&self.inner);
            g.state == DictationState::Listening && g.source == Some(Source::Key)
        };
        if key_recording {
            self.stop();
        }
    }

    /// Ends the recording and delivers the text.
    pub fn stop(&self) {
        let engine = {
            let g = lock(&self.inner);
            if g.state != DictationState::Listening {
                return;
            }
            g.running.as_ref().map(|r| r.engine.clone())
        };
        if let Some(e) = engine {
            e.ptt_up();
        }
    }

    /// Throws the recording away; no text is delivered. A recording that is about to start (models
    /// are loading) does not start.
    pub fn cancel(&self) {
        {
            let mut g = lock(&self.inner);
            g.cancels += 1;
            g.recording += 1;
            g.state = DictationState::Idle;
            g.source = None;
            g.started = None;
            // Under the lock, so that it cannot overtake or follow the commands of a new start.
            // Always sent, even if the state says idle: this is what closes the microphone.
            if let Some(r) = &g.running {
                r.engine.stop();
                r.engine.mark(g.recording);
            }
        }
        self.reporter.state(&self.inner);
    }

    /// Releases the models and devices (idle unloading). A running recording is cancelled first.
    pub fn unload(&self) {
        self.cancel();
        let running = lock(&self.inner).running.take();
        if let Some(r) = running {
            r.shut_down();
        }
    }

    /// Releases the models and devices unless a recording runs or is about to start. Returns
    /// whether they are released now. Unlike [`Self::unload`] this never costs the user a recording.
    pub fn unload_if_unused(&self) -> bool {
        let running = {
            let mut g = lock(&self.inner);
            if g.state != DictationState::Idle || g.starting > 0 {
                return false;
            }
            g.running.take()
        };
        if let Some(r) = running {
            r.shut_down();
        }
        true
    }

    fn start(&self, source: Source) -> Result<()> {
        lock(&self.inner).starting += 1;
        let result = self.start_counted(source);
        lock(&self.inner).starting -= 1;
        result
    }

    fn start_counted(&self, source: Source) -> Result<()> {
        let (needs_engine, cancels) = {
            let g = lock(&self.inner);
            (self.permit)()?;
            (g.running.is_none(), g.cancels)
        };
        // Load outside the lock: it takes seconds and the UI keeps asking for the status.
        if needs_engine {
            let parts = (self.factory)()?;
            let mut g = lock(&self.inner);
            if g.running.is_none() {
                let cfg = engine_config(&g.config);
                let engine = Engine::start(parts, cfg)?;
                let handle = engine.handle();
                let stop_pump = Arc::new(AtomicBool::new(false));
                let pump = spawn_pump(
                    engine,
                    stop_pump.clone(),
                    self.inner.clone(),
                    self.reporter.clone(),
                );
                g.running = Some(Running {
                    engine: handle,
                    stop_pump,
                    pump: Some(pump),
                });
            }
        }
        {
            let mut g = lock(&self.inner);
            if g.state != DictationState::Idle || g.cancels != cancels {
                return Ok(());
            }
            (self.permit)()?;
            g.state = DictationState::Listening;
            g.source = Some(source);
            g.started = Some(Instant::now());
            g.recording += 1;
            // Under the lock, so that the stop of a cancel right after this cannot overtake it.
            if let Some(r) = &g.running {
                r.engine.mark(g.recording);
                r.engine.ptt_down();
            }
        }
        self.reporter.state(&self.inner);
        Ok(())
    }
}

impl Drop for Dictation {
    fn drop(&mut self) {
        self.unload();
    }
}

fn engine_config(c: &DictationConfig) -> EngineConfig {
    let mut cfg = EngineConfig::default();
    cfg.session.mode = Mode::PushToTalk;
    cfg.session.voice_commands = false;
    cfg.session.language = c.language.clone();
    cfg.session.final_timeout_ms = c.final_timeout_ms;
    // No speaker: dictation never talks, so no echo cancellation and no synthesizer.
    cfg.echo_filter_ms = None;
    cfg
}

fn spawn_pump(
    engine: Engine,
    stop: Arc<AtomicBool>,
    inner: Arc<Mutex<Inner>>,
    reporter: Arc<Reporter>,
) -> JoinHandle<()> {
    let handle = engine.handle();
    std::thread::spawn(move || {
        let sink = &reporter.sink;
        // The recording the engine's events belong to.
        let mut marked = 0;
        // Applies a state the engine reported for recording `of`, unless that one is over.
        let set_state = |state: DictationState, of: u64| {
            {
                let mut g = lock(&inner);
                if g.recording != of || g.state == state {
                    return;
                }
                g.state = state;
                if state == DictationState::Idle {
                    g.source = None;
                    g.started = None;
                }
            }
            reporter.state(&inner);
        };
        while !stop.load(Ordering::SeqCst) {
            let overdue = {
                let mut g = lock(&inner);
                let limit = Duration::from_millis(g.config.max_recording_ms);
                let overdue = g.state == DictationState::Listening
                    && g.started.is_some_and(|t| t.elapsed() > limit);
                if overdue {
                    g.started = None; // Reported once.
                }
                overdue
            };
            if overdue {
                sink(VoiceEvent::AutoStopped);
                handle.ptt_up();
            }
            let Ok(ev) = engine.events().recv_timeout(Duration::from_millis(100)) else {
                continue;
            };
            if let EngineEvent::Mark(id) = ev {
                marked = id;
                continue;
            }
            // Text and results of a cancelled recording are dropped; problems are always told.
            let stale = lock(&inner).recording != marked;
            if stale && !matches!(ev, EngineEvent::Error(_)) {
                continue;
            }
            match ev {
                EngineEvent::State(State::Listening) => {
                    set_state(DictationState::Listening, marked)
                }
                EngineEvent::State(State::Transcribing) => {
                    set_state(DictationState::Transcribing, marked);
                }
                EngineEvent::State(State::Idle) => set_state(DictationState::Idle, marked),
                EngineEvent::State(_) => {}
                EngineEvent::InputLevel(db) => {
                    if lock(&inner).state == DictationState::Listening {
                        sink(VoiceEvent::Level { db });
                    }
                }
                EngineEvent::Partial(text) => sink(VoiceEvent::Partial { text }),
                EngineEvent::Submit(text) => {
                    sink(VoiceEvent::Transcript { text });
                    // Dictation has no answer to wait for: let the session return to idle.
                    handle.assistant_done();
                }
                EngineEvent::NoSpeech => sink(VoiceEvent::NoSpeech),
                EngineEvent::Timeout => sink(VoiceEvent::Timeout),
                EngineEvent::Error(message) => sink(VoiceEvent::Error { message }),
                _ => {}
            }
        }
    })
}
