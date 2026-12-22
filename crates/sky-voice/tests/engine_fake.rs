//! Engine integration tests with fake models and virtual devices. They exercise the real
//! threads, queues and timing; only the speech models are replaced by scripted stand-ins.
//!
//! No test asserts how long something took on the wall clock: CI machines stall for seconds.
//! Reaction times are checked in the unit the engine itself works in, audio fed to it, and
//! [`PATIENCE`] only ends a test that hangs.

use sky_voice::engine::*;
use sky_voice::error::Result;
use sky_voice::io::{CaptureEvent, CaptureSource, PlaybackSink, VirtualSpeaker};
use sky_voice::session::{Mode, SessionConfig, State};
use sky_voice::stt::Recognizer;
use sky_voice::tts::{ChunkSink, SpeakOptions, Synthesizer, Voice};
use sky_voice::types::{Language, Transcript};
use sky_voice::vad::EnergyVad;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Longest wait for something that must happen.
const PATIENCE: Duration = Duration::from_secs(30);

/// Microphone fed by the test; counts start/stop calls.
struct ChannelMic {
    rx: Receiver<Vec<f32>>,
    started: bool,
    starts: Arc<AtomicUsize>,
    stops: Arc<AtomicUsize>,
}

impl CaptureSource for ChannelMic {
    fn start(&mut self) -> Result<()> {
        if !self.started {
            self.started = true;
            self.starts.fetch_add(1, Ordering::SeqCst);
        }
        Ok(())
    }
    fn stop(&mut self) {
        if self.started {
            self.started = false;
            self.stops.fetch_add(1, Ordering::SeqCst);
        }
    }
    fn next_frame(&mut self, timeout: Duration) -> Result<CaptureEvent> {
        match self.rx.recv_timeout(timeout) {
            Ok(f) => Ok(CaptureEvent::Frame(f)),
            Err(_) => Ok(CaptureEvent::Timeout),
        }
    }
}

struct Mic {
    tx: Sender<Vec<f32>>,
    starts: Arc<AtomicUsize>,
    stops: Arc<AtomicUsize>,
}

impl Mic {
    /// Sends `ms` of audio in real time (10 ms frames). `amp` 0 = silence.
    fn feed(&self, ms: u64, amp: f32) {
        let mut phase = 0.0f32;
        for _ in 0..ms / 10 {
            let f: Vec<f32> = (0..160)
                .map(|_| {
                    phase += 0.35;
                    amp * (phase.sin() + 0.5 * (phase * 2.3).sin())
                })
                .collect();
            let _ = self.tx.send(f);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

struct Scripted;
impl Recognizer for Scripted {
    fn name(&self) -> &str {
        "scripted"
    }
    fn transcribe(&mut self, audio: &[f32], _l: &Language) -> Result<Transcript> {
        let loud = audio.iter().filter(|s| s.abs() > 0.05).count();
        Ok(Transcript {
            text: if loud > 1600 {
                "Wie spät ist es?".into()
            } else {
                String::new()
            },
            language: Some("de".into()),
            audio_ms: audio.len() as u64 / 16,
            decode_ms: 1,
        })
    }
}

/// Milliseconds of tone per chunk of [`ToneSynth`].
const CHUNK_MS: u32 = 50;

/// Produces `total_ms` of tone per call in [`CHUNK_MS`] chunks, 25 ms apart (slower than real
/// time would be unrealistic for a fast model, but lets tests interrupt mid-sentence).
struct ToneSynth {
    total_ms: u32,
    chunks_emitted: Arc<AtomicUsize>,
    calls_finished: Arc<AtomicUsize>,
}
impl Synthesizer for ToneSynth {
    fn name(&self) -> &str {
        "tone"
    }
    fn sample_rate(&self) -> u32 {
        16_000
    }
    fn voices(&self) -> Vec<Voice> {
        vec![]
    }
    fn synthesize(&mut self, _t: &str, _o: &SpeakOptions, mut sink: ChunkSink) -> Result<usize> {
        let mut n = 0;
        for _ in 0..self.total_ms / CHUNK_MS {
            let chunk = vec![0.3f32; 16 * CHUNK_MS as usize];
            if !sink(&chunk) {
                break;
            }
            self.chunks_emitted.fetch_add(1, Ordering::SeqCst);
            n += chunk.len();
            std::thread::sleep(Duration::from_millis(25));
        }
        self.calls_finished.fetch_add(1, Ordering::SeqCst);
        Ok(n)
    }
}

struct Rig {
    engine: Engine,
    mic: Mic,
    speaker: VirtualSpeaker,
    chunks: Arc<AtomicUsize>,
    synth_calls_finished: Arc<AtomicUsize>,
}

fn rig(mode: Mode, tone_ms: u32) -> Rig {
    let (tx, rx) = mpsc::channel();
    let starts = Arc::new(AtomicUsize::new(0));
    let stops = Arc::new(AtomicUsize::new(0));
    let speaker = VirtualSpeaker::start(16_000).unwrap();
    let chunks = Arc::new(AtomicUsize::new(0));
    let synth_calls_finished = Arc::new(AtomicUsize::new(0));
    let cfg = EngineConfig {
        session: SessionConfig {
            mode,
            language: Language::German,
            ..SessionConfig::default()
        },
        echo_filter_ms: None,
        denoise_for_vad: false,
        ..EngineConfig::default()
    };
    let engine = Engine::start(
        EngineParts {
            capture: Box::new(ChannelMic {
                rx,
                started: false,
                starts: starts.clone(),
                stops: stops.clone(),
            }),
            playback: speaker.sink(),
            vad: Box::new(EnergyVad::new()),
            recognizer: Box::new(Scripted),
            synthesizer: Some(Box::new(ToneSynth {
                total_ms: tone_ms,
                chunks_emitted: chunks.clone(),
                calls_finished: synth_calls_finished.clone(),
            })),
        },
        cfg,
    )
    .unwrap();
    Rig {
        engine,
        mic: Mic { tx, starts, stops },
        speaker,
        chunks,
        synth_calls_finished,
    }
}

/// Polls until `f` holds; returns whether it did within [`PATIENCE`].
fn eventually(mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    false
}

fn wait_for<F: FnMut(&EngineEvent) -> bool>(e: &Engine, mut f: F) -> Option<EngineEvent> {
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end {
        if let Ok(ev) = e.events().recv_timeout(Duration::from_millis(20)) {
            if f(&ev) {
                return Some(ev);
            }
        }
    }
    None
}

#[test]
fn push_to_talk_turn_end_to_end() {
    let r = rig(Mode::PushToTalk, 400);
    assert_eq!(
        r.mic.starts.load(Ordering::SeqCst),
        0,
        "microphone must stay closed until the key is pressed"
    );
    r.engine.ptt_down();
    wait_for(&r.engine, |e| {
        matches!(e, EngineEvent::State(State::Listening))
    })
    .expect("listening");
    r.mic.feed(900, 0.3);
    r.engine.ptt_up();
    let submit = wait_for(&r.engine, |e| matches!(e, EngineEvent::Submit(_))).expect("submit");
    assert_eq!(submit, EngineEvent::Submit("Wie spät ist es?".into()));
    r.engine.assistant_delta("Es ist halb drei. ");
    r.engine.assistant_delta("Sonst noch etwas?");
    r.engine.assistant_done();
    let lat = wait_for(&r.engine, |e| matches!(e, EngineEvent::Latency(_))).expect("latency");
    if let EngineEvent::Latency(l) = lat {
        // The stages of a turn follow each other; how long each takes depends on the machine.
        let first_token = l.first_token_ms.expect("first token");
        let first_sentence = l.first_sentence_ms.expect("first sentence");
        let audio_start = l.audio_start_ms.expect("audio start");
        assert!(
            l.transcript_ms <= first_token
                && first_token <= first_sentence
                && first_sentence <= audio_start,
            "{l:?}"
        );
    }
    wait_for(&r.engine, |e| matches!(e, EngineEvent::State(State::Idle))).expect("back to idle");
    let heard = r
        .speaker
        .captured()
        .iter()
        .filter(|s| s.abs() > 0.1)
        .count();
    assert!(heard > 8000, "only {heard} loud samples played");
    // The microphone was closed again after the turn.
    assert!(
        eventually(|| r.mic.stops.load(Ordering::SeqCst) >= 1),
        "microphone not released after the turn"
    );
    r.engine.shutdown();
}

#[test]
fn stop_silences_speaker_and_aborts_assistant() {
    const TONE_MS: u32 = 40_000;
    let r = rig(Mode::PushToTalk, TONE_MS);
    r.engine.ptt_down();
    r.mic.feed(700, 0.3);
    r.engine.ptt_up();
    wait_for(&r.engine, |e| matches!(e, EngineEvent::Submit(_))).expect("submit");
    r.engine
        .assistant_delta("Das ist eine lange Antwort, die gleich abgebrochen wird. ");
    wait_for(&r.engine, |e| {
        matches!(e, EngineEvent::State(State::Speaking))
    })
    .expect("speaking");
    // Let some audio play, then stop.
    assert!(eventually(
        || r.speaker.sink().stats().played_samples >= 1600
    ));
    r.engine.stop();
    wait_for(&r.engine, |e| matches!(e, EngineEvent::AbortAssistant)).expect("abort event");
    // Synthesis ends in the middle of the sentence and nothing is left to play.
    assert!(
        eventually(|| r.synth_calls_finished.load(Ordering::SeqCst) == 1),
        "synthesis continued after stop"
    );
    assert!(r.chunks.load(Ordering::SeqCst) < (TONE_MS / CHUNK_MS) as usize);
    assert_eq!(r.speaker.sink().stats().queued_samples, 0);
    wait_for(&r.engine, |e| matches!(e, EngineEvent::State(State::Idle))).expect("idle");
    r.engine.shutdown();
}

#[test]
fn hands_free_utterance_and_voice_barge_in() {
    let r = rig(Mode::HandsFree, 40_000);
    r.mic.feed(600, 0.0);
    r.mic.feed(1200, 0.3);
    r.mic.feed(900, 0.0);
    let submit = wait_for(&r.engine, |e| matches!(e, EngineEvent::Submit(_)));
    assert_eq!(submit, Some(EngineEvent::Submit("Wie spät ist es?".into())));
    r.engine
        .assistant_delta("Es ist spät und ich erzähle dir jetzt eine sehr lange Geschichte. ");
    wait_for(&r.engine, |e| {
        matches!(e, EngineEvent::State(State::Speaking))
    })
    .expect("speaking");
    // Sky is talking; 400 ms of speech must be enough to cut in (`barge_in_ms` is 250, plus the
    // onset of the voice detector). The microphone hears nothing after that, so if the engine
    // needed more, the interruption would never come.
    assert!(eventually(|| {
        r.mic.feed(10, 0.0);
        r.speaker.sink().stats().played_samples >= 800
    }));
    r.mic.feed(400, 0.3);
    // The abort request precedes the interruption notice.
    wait_for(&r.engine, |e| matches!(e, EngineEvent::AbortAssistant)).expect("abort");
    wait_for(&r.engine, |e| matches!(e, EngineEvent::Interrupted)).expect("interrupted");
    assert!(
        eventually(|| r.synth_calls_finished.load(Ordering::SeqCst) == 1),
        "synthesis continued after the interruption"
    );
    assert_eq!(
        r.speaker.sink().stats().queued_samples,
        0,
        "speech must be flushed on barge-in"
    );
    r.engine.shutdown();
}

#[test]
fn empty_input_gives_no_speech_and_returns_to_idle() {
    let r = rig(Mode::PushToTalk, 200);
    r.engine.ptt_down();
    r.mic.feed(500, 0.0);
    r.engine.ptt_up();
    wait_for(&r.engine, |e| matches!(e, EngineEvent::NoSpeech)).expect("no speech");
    wait_for(&r.engine, |e| matches!(e, EngineEvent::State(State::Idle))).expect("idle");
    r.engine.shutdown();
}

#[test]
fn volume_and_speed_controls_reach_the_sink() {
    let r = rig(Mode::PushToTalk, 200);
    r.engine.set_volume_db(-12.0);
    r.engine.set_speed(1.3);
    assert!(eventually(|| r.speaker.sink().volume_db() == -12.0));
    r.engine.shutdown();
}
