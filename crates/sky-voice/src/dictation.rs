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
//! * **Click**: [`Dictation::toggle`] starts, the next call stops and delivers the text. A
//!   forgotten recording ends by itself after [`DictationConfig::max_click_ms`].
//! * **Key**: [`Dictation::key_down`] starts, [`Dictation::key_up`] stops. Key presses are
//!   ignored while a click recording runs, and releasing a key never ends a click recording.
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
    /// A forgotten click recording was stopped.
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
    /// A click recording that is still running after this long is stopped.
    pub max_click_ms: u64,
    /// Recognizer wait limit after the recording ended.
    pub final_timeout_ms: u64,
}

impl Default for DictationConfig {
    fn default() -> Self {
        Self {
            language: Language::Auto,
            max_click_ms: 120_000,
            final_timeout_ms: 8_000,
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

struct Inner {
    running: Option<Running>,
    state: DictationState,
    source: Option<Source>,
    started: Option<Instant>,
    config: DictationConfig,
}

/// Dictation controller. Cheap to share behind an `Arc`.
pub struct Dictation {
    factory: PartsFactory,
    sink: EventSink,
    inner: Arc<Mutex<Inner>>,
}

fn lock(m: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Dictation {
    /// Creates a controller. Nothing is loaded until the first recording starts.
    pub fn new(factory: PartsFactory, sink: EventSink, config: DictationConfig) -> Self {
        Self {
            factory,
            sink,
            inner: Arc::new(Mutex::new(Inner {
                running: None,
                state: DictationState::Idle,
                source: None,
                started: None,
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

    /// Throws the recording away; no text is delivered.
    pub fn cancel(&self) {
        let engine = {
            let mut g = lock(&self.inner);
            if g.state == DictationState::Idle {
                return;
            }
            g.state = DictationState::Idle;
            g.source = None;
            g.started = None;
            g.running.as_ref().map(|r| r.engine.clone())
        };
        if let Some(e) = engine {
            e.stop();
        }
        (self.sink)(VoiceEvent::State {
            state: DictationState::Idle,
        });
    }

    /// Releases the models and devices (idle unloading). A running recording is cancelled first.
    pub fn unload(&self) {
        self.cancel();
        let running = lock(&self.inner).running.take();
        if let Some(mut r) = running {
            r.stop_pump.store(true, Ordering::SeqCst);
            if let Some(p) = r.pump.take() {
                let _ = p.join();
            }
            // The pump thread owned the engine; it shut it down and closed the devices on exit.
            drop(r);
        }
    }

    fn start(&self, source: Source) -> Result<()> {
        // Load outside the lock: it takes seconds and the UI keeps asking for the status.
        let needs_engine = lock(&self.inner).running.is_none();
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
                    self.sink.clone(),
                );
                g.running = Some(Running {
                    engine: handle,
                    stop_pump,
                    pump: Some(pump),
                });
            }
        }
        let engine = {
            let mut g = lock(&self.inner);
            if g.state != DictationState::Idle {
                return Ok(());
            }
            g.state = DictationState::Listening;
            g.source = Some(source);
            g.started = Some(Instant::now());
            g.running.as_ref().map(|r| r.engine.clone())
        };
        if let Some(e) = engine {
            e.ptt_down();
        }
        (self.sink)(VoiceEvent::State {
            state: DictationState::Listening,
        });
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
    sink: EventSink,
) -> JoinHandle<()> {
    let handle = engine.handle();
    std::thread::spawn(move || {
        let set_state = |state: DictationState| {
            let mut g = lock(&inner);
            if g.state == state {
                return false;
            }
            g.state = state;
            if state == DictationState::Idle {
                g.source = None;
                g.started = None;
            }
            true
        };
        while !stop.load(Ordering::SeqCst) {
            // A forgotten click recording ends by itself.
            let overdue = {
                let g = lock(&inner);
                g.state == DictationState::Listening
                    && g.source == Some(Source::Click)
                    && g.started
                        .is_some_and(|t| t.elapsed() > Duration::from_millis(g.config.max_click_ms))
            };
            if overdue {
                sink(VoiceEvent::AutoStopped);
                handle.ptt_up();
            }
            let Ok(ev) = engine.events().recv_timeout(Duration::from_millis(100)) else {
                continue;
            };
            match ev {
                EngineEvent::State(State::Listening) => {
                    if set_state(DictationState::Listening) {
                        sink(VoiceEvent::State {
                            state: DictationState::Listening,
                        });
                    }
                }
                EngineEvent::State(State::Transcribing) => {
                    if set_state(DictationState::Transcribing) {
                        sink(VoiceEvent::State {
                            state: DictationState::Transcribing,
                        });
                    }
                }
                EngineEvent::State(State::Idle) => {
                    if set_state(DictationState::Idle) {
                        sink(VoiceEvent::State {
                            state: DictationState::Idle,
                        });
                    }
                }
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
