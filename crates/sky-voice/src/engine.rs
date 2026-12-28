//! The runtime that connects devices, models and the conversation [`Session`].
//!
//! Threads (all plain `std::thread`, no async runtime needed):
//!
//! * **capture**: reads microphone frames, runs echo cancellation, noise suppression and the
//!   VAD, and forwards frames. The microphone stream is open only while the session wants audio
//!   (push-to-talk held, or hands-free mode enabled).
//! * **stt**: decodes utterances and partials; never blocks the controller.
//! * **tts**: synthesizes sentences into the playback queue; stops within one chunk when the
//!   generation counter changes (barge-in).
//! * **control**: owns the [`Session`], applies its actions, emits [`EngineEvent`]s.
//!
//! Audio is held only in bounded in-memory buffers and is never written to disk.

use crate::aec::EchoCanceller;
use crate::audio::{dbfs, rms, PreRoll};
use crate::commands::VoiceCommand;
use crate::denoise::Denoiser;
use crate::error::{Result, VoiceError};
use crate::io::{CaptureEvent, CaptureSource, PlaybackSink, RingPlayback};
use crate::session::{Action, Event, Input, Latency, Mode, Session, SessionConfig, State};
use crate::stt::{Recognizer, StreamingConfig, StreamingTranscriber};
use crate::tts::{clamp_speed, SpeakOptions, Synthesizer};
use crate::types::{Language, FRAME_MS, PIPELINE_RATE};
use crate::vad::Vad;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Engine settings.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Conversation behaviour.
    pub session: SessionConfig,
    /// Streaming recognition parameters.
    pub stt: StreamingConfig,
    /// Echo canceller filter length; `None` disables it. Only used in hands-free mode.
    pub echo_filter_ms: Option<u32>,
    /// Run RNNoise before the VAD.
    pub denoise_for_vad: bool,
    /// Feed denoised audio (instead of the echo-cancelled signal) to the recognizer.
    /// Off by default: recognizers usually do better on unprocessed audio.
    pub denoise_for_stt: bool,
    /// Initial speaker index and speed.
    pub speak: SpeakOptions,
    /// Recording continues this long after push-to-talk is released, so the last syllable is
    /// not cut off by the device buffer. Zero disables the tail.
    pub ptt_release_tail_ms: u64,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            session: SessionConfig::default(),
            stt: StreamingConfig::default(),
            echo_filter_ms: Some(250),
            denoise_for_vad: true,
            denoise_for_stt: false,
            speak: SpeakOptions::default(),
            ptt_release_tail_ms: 120,
        }
    }
}

/// Everything the engine needs from the outside.
pub struct EngineParts {
    /// Microphone.
    pub capture: Box<dyn CaptureSource>,
    /// Speaker queue (also provides the echo reference).
    pub playback: Arc<RingPlayback>,
    /// Voice activity detector.
    pub vad: Box<dyn Vad>,
    /// Speech recognizer.
    pub recognizer: Box<dyn Recognizer>,
    /// Speech synthesizer; `None` makes Sky silent (text answers only).
    pub synthesizer: Option<Box<dyn Synthesizer>>,
}

/// Events for the host application.
#[derive(Debug, Clone, PartialEq)]
pub enum EngineEvent {
    /// Conversation state changed.
    State(State),
    /// Live transcript hypothesis.
    Partial(String),
    /// Final transcript; the host must send it to the assistant and stream the answer back.
    Submit(String),
    /// A local voice command was executed.
    Command(VoiceCommand),
    /// The host must cancel the running assistant answer.
    AbortAssistant,
    /// The user interrupted Sky.
    Interrupted,
    /// The utterance contained no speech.
    NoSpeech,
    /// The recognizer took too long.
    Timeout,
    /// Latency breakdown of the last answer.
    Latency(Latency),
    /// The microphone was switched off by voice command.
    MicrophoneOff,
    /// Input level in dBFS, about ten times per second while listening.
    InputLevel(f32),
    /// A recoverable problem (device lost, synthesis failed).
    Error(String),
    /// Everything sent before [`EngineHandle::mark`] was called with this number has been handled:
    /// later events belong to later commands.
    Mark(u64),
}

#[derive(Debug)]
enum Control {
    PttDown,
    PttUp,
    Stop,
    Delta(String),
    Done,
    SetMode(Mode),
    SetLanguage(Language),
    SetVolumeDb(f32),
    SetSpeed(f32),
    SetSpeaker(i32),
    Mark(u64),
}

enum Msg {
    Ctl(Control),
    Frame { asr: Vec<f32>, speech: bool },
    SttPartial { seq: u64, text: String },
    SttFinal { seq: u64, text: String },
    SttError { seq: u64, message: String },
    TtsError(String),
    CaptureError(String),
    Shutdown,
}

enum SttJob {
    Begin {
        seq: u64,
        preroll: Vec<f32>,
        language: Language,
    },
    Audio {
        seq: u64,
        samples: Vec<f32>,
    },
    Finalize {
        seq: u64,
    },
    Abort,
    Shutdown,
}

enum TtsJob {
    Speak { text: String, generation: u64 },
    Shutdown,
}

struct Gate {
    open: Mutex<bool>,
    cv: Condvar,
}

impl Gate {
    fn set(&self, v: bool) {
        *lock(&self.open) = v;
        self.cv.notify_all();
    }
    fn is_open(&self) -> bool {
        *lock(&self.open)
    }
    fn wait_open(&self, timeout: Duration) -> bool {
        let g = lock(&self.open);
        let (g, _) = self
            .cv
            .wait_timeout_while(g, timeout, |open| !*open)
            .unwrap_or_else(|e| e.into_inner());
        *g
    }
}

/// Cloneable, thread-safe control handle (for the thread that streams the assistant answer).
#[derive(Clone)]
pub struct EngineHandle {
    tx: Sender<Msg>,
}

impl EngineHandle {
    fn send(&self, c: Control) {
        let _ = self.tx.send(Msg::Ctl(c));
    }
    /// Next piece of the assistant answer.
    pub fn assistant_delta(&self, text: &str) {
        self.send(Control::Delta(text.to_string()));
    }
    /// The assistant answer is complete.
    pub fn assistant_done(&self) {
        self.send(Control::Done);
    }
    /// Global stop.
    pub fn stop(&self) {
        self.send(Control::Stop);
    }
    /// Push-to-talk key pressed.
    pub fn ptt_down(&self) {
        self.send(Control::PttDown);
    }
    /// Push-to-talk key released.
    pub fn ptt_up(&self) {
        self.send(Control::PttUp);
    }
    /// Answers with [`EngineEvent::Mark`] once every earlier command was handled, so that the host
    /// can tell the events of one recording from those of the one before.
    pub fn mark(&self, id: u64) {
        self.send(Control::Mark(id));
    }
    /// Changes the expected language.
    pub fn set_language(&self, language: Language) {
        self.send(Control::SetLanguage(language));
    }
}

/// Handle to a running engine.
pub struct Engine {
    tx: Sender<Msg>,
    events: Receiver<EngineEvent>,
    threads: Vec<JoinHandle<()>>,
    gate: Arc<Gate>,
    stt_tx: Sender<SttJob>,
    tts_tx: Option<Sender<TtsJob>>,
    running: Arc<AtomicBool>,
}

impl Engine {
    /// Starts all threads. Fails if echo cancellation or noise suppression cannot be created.
    pub fn start(parts: EngineParts, cfg: EngineConfig) -> Result<Engine> {
        let (tx, rx) = mpsc::channel::<Msg>();
        let (ev_tx, ev_rx) = mpsc::channel::<EngineEvent>();
        let (stt_tx, stt_rx) = mpsc::channel::<SttJob>();
        let running = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(Gate {
            open: Mutex::new(false),
            cv: Condvar::new(),
        });
        let hands_free = Arc::new(AtomicBool::new(cfg.session.mode == Mode::HandsFree));
        let generation = Arc::new(AtomicU64::new(0));
        let pending_tts = Arc::new(AtomicU64::new(0));
        let speed_bits = Arc::new(AtomicU32::new(clamp_speed(cfg.speak.speed).to_bits()));
        let speaker = Arc::new(AtomicI32::new(cfg.speak.speaker));
        let mut threads = Vec::new();

        // --- capture thread ---
        let aec = match (cfg.echo_filter_ms, cfg.session.mode) {
            (Some(ms), _) => Some(EchoCanceller::new(ms)?),
            _ => None,
        };
        let denoiser = if cfg.denoise_for_vad || cfg.denoise_for_stt {
            Some(Denoiser::new()?)
        } else {
            None
        };
        {
            let mut cap = CaptureThread {
                source: parts.capture,
                vad: parts.vad,
                aec,
                denoiser,
                playback: parts.playback.clone(),
                hands_free: hands_free.clone(),
                denoise_for_vad: cfg.denoise_for_vad,
                denoise_for_stt: cfg.denoise_for_stt,
                gate: gate.clone(),
                tx: tx.clone(),
                running: running.clone(),
                started: false,
            };
            threads.push(
                std::thread::Builder::new()
                    .name("sky-capture".into())
                    .spawn(move || cap.run())?,
            );
        }

        // --- stt thread ---
        {
            let tx = tx.clone();
            let stt_cfg = cfg.stt.clone();
            let lang = cfg.session.language.clone();
            let rec = parts.recognizer;
            threads.push(
                std::thread::Builder::new()
                    .name("sky-stt".into())
                    .spawn(move || {
                        stt_thread(rec, stt_cfg, lang, stt_rx, tx);
                    })?,
            );
        }

        // --- tts thread ---
        let tts_tx =
            if let Some(synth) = parts.synthesizer {
                let (ttx, trx) = mpsc::channel::<TtsJob>();
                let tx = tx.clone();
                let playback = parts.playback.clone();
                let (g, p, sp, spk) = (
                    generation.clone(),
                    pending_tts.clone(),
                    speed_bits.clone(),
                    speaker.clone(),
                );
                threads.push(std::thread::Builder::new().name("sky-tts".into()).spawn(
                    move || {
                        tts_thread(synth, playback, trx, tx, g, p, sp, spk);
                    },
                )?);
                Some(ttx)
            } else {
                None
            };

        // --- control thread ---
        {
            let mut c = ControlThread {
                session: Session::new(cfg.session.clone()),
                cfg,
                rx,
                ev: ev_tx,
                stt_tx: stt_tx.clone(),
                tts_tx: tts_tx.clone(),
                playback: parts.playback,
                gate: gate.clone(),
                hands_free,
                generation,
                pending_tts,
                speed_bits,
                speaker,
                preroll: PreRoll::new(PIPELINE_RATE as usize),
                utterance_active: false,
                seq: 0,
                started: Instant::now(),
                played_baseline: None,
                last_level: Instant::now(),
                ptt_up_at: None,
            };
            threads.push(
                std::thread::Builder::new()
                    .name("sky-control".into())
                    .spawn(move || c.run())?,
            );
        }

        Ok(Engine {
            tx,
            events: ev_rx,
            threads,
            gate,
            stt_tx,
            tts_tx,
            running,
        })
    }

    fn send(&self, c: Control) {
        let _ = self.tx.send(Msg::Ctl(c));
    }

    /// Push-to-talk key pressed.
    pub fn ptt_down(&self) {
        self.send(Control::PttDown);
    }
    /// Push-to-talk key released.
    pub fn ptt_up(&self) {
        self.send(Control::PttUp);
    }
    /// Global stop (button, shortcut): silences Sky and cancels everything.
    pub fn stop(&self) {
        self.send(Control::Stop);
    }
    /// Next piece of the assistant answer.
    pub fn assistant_delta(&self, text: &str) {
        self.send(Control::Delta(text.to_string()));
    }
    /// The assistant answer is complete.
    pub fn assistant_done(&self) {
        self.send(Control::Done);
    }
    /// Switches between push-to-talk and hands-free (only while idle).
    pub fn set_mode(&self, mode: Mode) {
        self.send(Control::SetMode(mode));
    }
    /// Sets the expected language.
    pub fn set_language(&self, language: Language) {
        self.send(Control::SetLanguage(language));
    }
    /// Sets the speech volume in dB (-40..=6).
    pub fn set_volume_db(&self, db: f32) {
        self.send(Control::SetVolumeDb(db));
    }
    /// Sets the speech speed factor.
    pub fn set_speed(&self, speed: f32) {
        self.send(Control::SetSpeed(speed));
    }
    /// Selects a voice (speaker index of the loaded model).
    pub fn set_speaker(&self, speaker: i32) {
        self.send(Control::SetSpeaker(speaker));
    }
    /// A cloneable handle for use from other threads.
    pub fn handle(&self) -> EngineHandle {
        EngineHandle {
            tx: self.tx.clone(),
        }
    }
    /// Receiver for engine events.
    pub fn events(&self) -> &Receiver<EngineEvent> {
        &self.events
    }

    /// Stops all threads and releases devices.
    pub fn shutdown(mut self) {
        self.shutdown_inner();
    }

    fn shutdown_inner(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        let _ = self.tx.send(Msg::Shutdown);
        let _ = self.stt_tx.send(SttJob::Shutdown);
        if let Some(t) = &self.tts_tx {
            let _ = t.send(TtsJob::Shutdown);
        }
        self.gate.set(true);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.shutdown_inner();
    }
}

// ---------------------------------------------------------------- capture

struct CaptureThread {
    source: Box<dyn CaptureSource>,
    vad: Box<dyn Vad>,
    aec: Option<EchoCanceller>,
    denoiser: Option<Denoiser>,
    playback: Arc<RingPlayback>,
    hands_free: Arc<AtomicBool>,
    denoise_for_vad: bool,
    denoise_for_stt: bool,
    gate: Arc<Gate>,
    tx: Sender<Msg>,
    running: Arc<AtomicBool>,
    started: bool,
}

impl CaptureThread {
    fn run(&mut self) {
        while self.running.load(Ordering::Relaxed) {
            if !self.gate.is_open() {
                if self.started {
                    self.source.stop();
                    self.started = false;
                    self.vad.reset();
                }
                self.gate.wait_open(Duration::from_millis(500));
                continue;
            }
            if !self.started {
                if let Err(e) = self.source.start() {
                    let _ = self.tx.send(Msg::CaptureError(e.to_string()));
                    self.gate.set(false);
                    continue;
                }
                self.started = true;
            }
            match self.source.next_frame(Duration::from_millis(50)) {
                Ok(CaptureEvent::Frame(f)) => self.process(f),
                Ok(CaptureEvent::Timeout) => {}
                Ok(CaptureEvent::Ended) => {
                    let _ = self.tx.send(Msg::CaptureError("audio input ended".into()));
                    self.source.stop();
                    self.started = false;
                    self.gate.set(false);
                }
                Err(e) => {
                    let _ = self.tx.send(Msg::CaptureError(e.to_string()));
                    self.source.stop();
                    self.started = false;
                    self.gate.set(false);
                }
            }
        }
        self.source.stop();
    }

    fn process(&mut self, mic: Vec<f32>) {
        let mut cleaned = mic;
        // Echo cancellation only matters while the microphone can hear the speaker.
        if let Some(aec) = self.aec.as_mut() {
            if self.hands_free.load(Ordering::Relaxed) {
                aec.render(&self.playback.take_reference());
                if let Ok(c) = aec.process_capture(&cleaned) {
                    cleaned = c;
                }
            }
        }
        let denoised = match self.denoiser.as_mut() {
            Some(d) if self.denoise_for_vad || self.denoise_for_stt => {
                d.process_frame(&cleaned).ok()
            }
            _ => None,
        };
        let vad_in: &[f32] = if self.denoise_for_vad {
            denoised.as_deref().unwrap_or(&cleaned)
        } else {
            &cleaned
        };
        let speech = self.vad.process(vad_in).unwrap_or(false);
        let asr = if self.denoise_for_stt {
            denoised.unwrap_or(cleaned)
        } else {
            cleaned
        };
        let _ = self.tx.send(Msg::Frame { asr, speech });
    }
}

// ---------------------------------------------------------------- stt

fn stt_thread(
    rec: Box<dyn Recognizer>,
    cfg: StreamingConfig,
    lang: Language,
    rx: Receiver<SttJob>,
    tx: Sender<Msg>,
) {
    let mut t = StreamingTranscriber::new(rec, cfg, lang);
    let mut seq = 0u64;
    let mut active = false;
    let mut backlog: Option<SttJob> = None;
    loop {
        let job = match backlog.take() {
            Some(j) => j,
            None => match rx.recv() {
                Ok(j) => j,
                Err(_) => return,
            },
        };
        match job {
            SttJob::Shutdown => return,
            SttJob::Begin {
                seq: s,
                preroll,
                language,
            } => {
                seq = s;
                active = true;
                t.set_language(language);
                t.begin(&preroll);
            }
            SttJob::Abort => {
                active = false;
                t.abort();
            }
            SttJob::Audio {
                seq: s,
                mut samples,
            } => {
                if !active || s != seq {
                    continue;
                }
                // Merge queued audio so one decode covers everything that arrived meanwhile.
                while let Ok(next) = rx.try_recv() {
                    match next {
                        SttJob::Audio {
                            seq: s2,
                            samples: more,
                        } if s2 == seq => samples.extend(more),
                        other => {
                            backlog = Some(other);
                            break;
                        }
                    }
                }
                if matches!(backlog, Some(SttJob::Finalize { .. }) | Some(SttJob::Abort)) {
                    // No point decoding a partial right before the final.
                    t.push_without_decode(&samples);
                    continue;
                }
                match t.push(&samples) {
                    Ok(Some(p)) => {
                        let _ = tx.send(Msg::SttPartial { seq, text: p.text });
                    }
                    Ok(None) => {}
                    Err(e) => {
                        // Once per recording: the audio still queued would only fail again.
                        active = false;
                        t.abort();
                        let _ = tx.send(Msg::SttError {
                            seq,
                            message: e.to_string(),
                        });
                    }
                }
            }
            SttJob::Finalize { seq: s } => {
                if !active || s != seq {
                    continue;
                }
                active = false;
                match t.finish() {
                    Ok(f) => {
                        let _ = tx.send(Msg::SttFinal { seq, text: f.text });
                    }
                    Err(e) => {
                        let _ = tx.send(Msg::SttError {
                            seq,
                            message: e.to_string(),
                        });
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------- tts

#[allow(clippy::too_many_arguments)]
fn tts_thread(
    mut synth: Box<dyn Synthesizer>,
    playback: Arc<RingPlayback>,
    rx: Receiver<TtsJob>,
    tx: Sender<Msg>,
    generation: Arc<AtomicU64>,
    pending: Arc<AtomicU64>,
    speed_bits: Arc<AtomicU32>,
    speaker: Arc<AtomicI32>,
) {
    let rate = synth.sample_rate();
    while let Ok(job) = rx.recv() {
        match job {
            TtsJob::Shutdown => return,
            TtsJob::Speak {
                text,
                generation: g,
            } => {
                if generation.load(Ordering::SeqCst) == g {
                    let opts = SpeakOptions {
                        speaker: speaker.load(Ordering::Relaxed),
                        speed: f32::from_bits(speed_bits.load(Ordering::Relaxed)),
                    };
                    let (pb, gen2) = (playback.clone(), generation.clone());
                    let sink = Box::new(move |chunk: &[f32]| {
                        if gen2.load(Ordering::SeqCst) != g {
                            return false;
                        }
                        let queued = pb.enqueue(chunk, rate).is_ok();
                        if gen2.load(Ordering::SeqCst) != g {
                            // Interrupted between the check and the enqueue: the flush of the
                            // interruption came too early for this chunk. Only this thread
                            // queues speech, so nothing newer can be lost.
                            pb.flush();
                            return false;
                        }
                        queued
                    });
                    if let Err(e) = synth.synthesize(&text, &opts, sink) {
                        let _ = tx.send(Msg::TtsError(e.to_string()));
                    }
                }
                pending.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }
}

// ---------------------------------------------------------------- control

struct ControlThread {
    session: Session,
    cfg: EngineConfig,
    rx: Receiver<Msg>,
    ev: Sender<EngineEvent>,
    stt_tx: Sender<SttJob>,
    tts_tx: Option<Sender<TtsJob>>,
    playback: Arc<RingPlayback>,
    gate: Arc<Gate>,
    hands_free: Arc<AtomicBool>,
    generation: Arc<AtomicU64>,
    pending_tts: Arc<AtomicU64>,
    speed_bits: Arc<AtomicU32>,
    speaker: Arc<AtomicI32>,
    preroll: PreRoll,
    utterance_active: bool,
    seq: u64,
    started: Instant,
    played_baseline: Option<u64>,
    last_level: Instant,
    ptt_up_at: Option<Instant>,
}

impl ControlThread {
    fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }

    fn run(&mut self) {
        self.gate.set(self.session.wants_audio());
        loop {
            let busy = self.session.state() != State::Idle
                || self.hands_free.load(Ordering::Relaxed)
                || self.ptt_up_at.is_some();
            let timeout = if busy {
                Duration::from_millis(15)
            } else {
                Duration::from_millis(250)
            };
            match self.rx.recv_timeout(timeout) {
                Ok(Msg::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                Ok(msg) => self.handle(msg),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            if self.ptt_up_at.is_some_and(|t| Instant::now() >= t) {
                self.ptt_up_at = None;
                self.feed(Input::PttUp);
            }
            self.poll_playback();
            let now = self.now_ms();
            let a = self.session.handle(Input::Tick, now);
            self.apply(a);
            self.gate.set(self.session.wants_audio());
        }
        self.preroll.wipe();
        self.gate.set(false);
    }

    fn feed(&mut self, input: Input) {
        let now = self.now_ms();
        let a = self.session.handle(input, now);
        self.apply(a);
    }

    fn handle(&mut self, msg: Msg) {
        match msg {
            Msg::Shutdown => {}
            Msg::Ctl(c) => self.control(c),
            Msg::Frame { asr, speech } => {
                if self.cfg.session.mode == Mode::HandsFree
                    && self.hands_free.load(Ordering::Relaxed)
                {
                    self.preroll.push(&asr);
                }
                let was_active = self.utterance_active;
                if was_active {
                    let _ = self.stt_tx.send(SttJob::Audio {
                        seq: self.seq,
                        samples: asr.clone(),
                    });
                }
                if self.last_level.elapsed() >= Duration::from_millis(100) {
                    self.last_level = Instant::now();
                    let _ = self.ev.send(EngineEvent::InputLevel(dbfs(rms(&asr))));
                }
                self.feed(Input::Frame {
                    speech,
                    ms: FRAME_MS,
                });
            }
            Msg::SttPartial { seq, text } if seq == self.seq => self.feed(Input::SttPartial(text)),
            Msg::SttFinal { seq, text } if seq == self.seq => self.feed(Input::SttFinal { text }),
            Msg::SttError { seq, message } if seq == self.seq => {
                let _ = self.ev.send(EngineEvent::Error(format!(
                    "speech recognition failed: {message}"
                )));
                // Ends the recording, also while the user still speaks: nothing would come of it.
                self.feed(Input::Stop);
            }
            Msg::SttPartial { .. } | Msg::SttFinal { .. } | Msg::SttError { .. } => {}
            Msg::TtsError(m) => {
                let _ = self
                    .ev
                    .send(EngineEvent::Error(format!("speech synthesis failed: {m}")));
            }
            Msg::CaptureError(m) => {
                let _ = self.ev.send(EngineEvent::Error(format!("microphone: {m}")));
                if self.utterance_active {
                    self.abort_utterance();
                }
                self.feed(Input::Stop);
            }
        }
    }

    fn control(&mut self, c: Control) {
        match c {
            Control::PttDown => {
                if self.ptt_up_at.take().is_some() {
                    self.feed(Input::PttUp);
                }
                self.feed(Input::PttDown);
            }
            Control::PttUp => {
                let tail = self.cfg.ptt_release_tail_ms;
                if tail == 0 {
                    self.feed(Input::PttUp);
                } else if self.ptt_up_at.is_none() {
                    self.ptt_up_at = Some(Instant::now() + Duration::from_millis(tail));
                }
            }
            Control::Stop => {
                self.ptt_up_at = None;
                self.feed(Input::Stop);
            }
            Control::Delta(d) => self.feed(Input::AssistantDelta(d)),
            Control::Done => self.feed(Input::AssistantDone),
            Control::SetMode(m) => {
                if self.session.set_mode(m) {
                    self.cfg.session.mode = m;
                    self.hands_free
                        .store(m == Mode::HandsFree, Ordering::Relaxed);
                    self.preroll.wipe();
                }
            }
            Control::SetLanguage(l) => {
                self.cfg.session.language = l.clone();
                self.session.set_language(l);
            }
            Control::SetVolumeDb(db) => self.playback.set_volume_db(db),
            Control::SetSpeed(s) => self
                .speed_bits
                .store(clamp_speed(s).to_bits(), Ordering::Relaxed),
            Control::SetSpeaker(s) => self.speaker.store(s, Ordering::Relaxed),
            Control::Mark(id) => {
                let _ = self.ev.send(EngineEvent::Mark(id));
            }
        }
    }

    fn abort_utterance(&mut self) {
        self.utterance_active = false;
        self.seq += 1;
        let _ = self.stt_tx.send(SttJob::Abort);
    }

    fn poll_playback(&mut self) {
        let stats = self.playback.stats();
        if let Some(base) = self.played_baseline {
            if stats.played_samples > base {
                self.played_baseline = None;
                let now = self.now_ms();
                let a = self.session.handle(Input::PlaybackStarted, now);
                self.apply(a);
            }
        }
        if self.session.state() == State::Speaking
            && self.played_baseline.is_none()
            && stats.queued_samples == 0
            && self.pending_tts.load(Ordering::SeqCst) == 0
        {
            let now = self.now_ms();
            let a = self.session.handle(Input::PlaybackDrained, now);
            self.apply(a);
        }
    }

    fn flush_speech(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.playback.flush();
        self.played_baseline = None;
    }

    fn apply(&mut self, actions: Vec<Action>) {
        for a in actions {
            match a {
                Action::BeginUtterance { preroll_ms } => {
                    self.seq += 1;
                    self.utterance_active = true;
                    let n = (preroll_ms * u64::from(PIPELINE_RATE) / 1000) as usize;
                    let mut pre = self.preroll.drain();
                    if pre.len() > n {
                        pre.drain(..pre.len() - n);
                    }
                    let _ = self.stt_tx.send(SttJob::Begin {
                        seq: self.seq,
                        preroll: pre,
                        language: self.cfg.session.language.clone(),
                    });
                }
                Action::FinalizeUtterance => {
                    self.utterance_active = false;
                    let _ = self.stt_tx.send(SttJob::Finalize { seq: self.seq });
                }
                Action::AbortUtterance => self.abort_utterance(),
                Action::Submit(t) => {
                    let _ = self.ev.send(EngineEvent::Submit(t));
                }
                Action::AbortAssistant => {
                    let _ = self.ev.send(EngineEvent::AbortAssistant);
                }
                Action::Speak(text) => {
                    if let Some(tts) = &self.tts_tx {
                        if self.played_baseline.is_none()
                            && self.pending_tts.load(Ordering::SeqCst) == 0
                            && self.playback.stats().queued_samples == 0
                        {
                            self.played_baseline = Some(self.playback.stats().played_samples);
                        }
                        self.pending_tts.fetch_add(1, Ordering::SeqCst);
                        let g = self.generation.load(Ordering::SeqCst);
                        let _ = tts.send(TtsJob::Speak {
                            text,
                            generation: g,
                        });
                    }
                }
                Action::StopSpeaking => self.flush_speech(),
                Action::AdjustVolumeDb(d) => {
                    self.playback.set_volume_db(self.playback.volume_db() + d);
                }
                Action::AdjustSpeed(f) => {
                    let cur = f32::from_bits(self.speed_bits.load(Ordering::Relaxed));
                    self.speed_bits
                        .store(clamp_speed(cur * f).to_bits(), Ordering::Relaxed);
                }
                Action::MicrophoneOff => {
                    let _ = self.ev.send(EngineEvent::MicrophoneOff);
                }
                Action::Notify(e) => {
                    let ev = match e {
                        Event::StateChanged(s) => EngineEvent::State(s),
                        Event::Partial(t) => EngineEvent::Partial(t),
                        Event::Transcript(_) => continue,
                        Event::Command(c) => EngineEvent::Command(c),
                        Event::Interrupted => EngineEvent::Interrupted,
                        Event::NoSpeech => EngineEvent::NoSpeech,
                        Event::Timeout => EngineEvent::Timeout,
                        Event::Latency(l) => EngineEvent::Latency(l),
                    };
                    let _ = self.ev.send(ev);
                }
            }
        }
    }
}

/// Error helper for hosts that want a typed failure when no recognizer is configured.
pub fn missing(what: &str) -> VoiceError {
    VoiceError::Config(format!("{what} is not configured"))
}
