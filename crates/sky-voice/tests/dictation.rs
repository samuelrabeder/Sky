//! Dictation controller tests with a scripted recognizer and a virtual microphone. The engine
//! threads, queues and timing are the real ones.

use sky_voice::dictation::{
    Dictation, DictationConfig, DictationState, EventSink, PartsFactory, Permit, Source, VoiceEvent,
};
use sky_voice::engine::EngineParts;
use sky_voice::error::{Result, VoiceError};
use sky_voice::io::{CaptureEvent, CaptureSource, VirtualSpeaker};
use sky_voice::stt::{Deferred, Recognizer};
use sky_voice::types::{Language, Transcript};
use sky_voice::vad::EnergyVad;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Longest wait for something that must happen; only ends a test that hangs.
const PATIENCE: Duration = Duration::from_secs(30);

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

/// Returns the configured text when the audio contains speech, else nothing.
struct Scripted(Arc<Mutex<String>>);
impl Recognizer for Scripted {
    fn name(&self) -> &str {
        "scripted"
    }
    fn transcribe(&mut self, audio: &[f32], _l: &Language) -> Result<Transcript> {
        let loud = audio.iter().filter(|s| s.abs() > 0.05).count();
        Ok(Transcript {
            text: if loud > 1600 {
                self.0.lock().unwrap().clone()
            } else {
                String::new()
            },
            language: Some("de".into()),
            audio_ms: audio.len() as u64 / 16,
            decode_ms: 1,
        })
    }
}

struct Rig {
    dict: Dictation,
    events: Arc<Mutex<Vec<VoiceEvent>>>,
    mic_tx: Arc<Mutex<Option<Sender<Vec<f32>>>>>,
    loads: Arc<AtomicUsize>,
    starts: Arc<AtomicUsize>,
    stops: Arc<AtomicUsize>,
    text: Arc<Mutex<String>>,
    allowed: Arc<AtomicBool>,
    /// Building the parts waits while a test holds this.
    loading: Arc<Mutex<()>>,
    /// The recognizer keeps loading in the background while a test holds this.
    model: Arc<Mutex<()>>,
    broken: Arc<AtomicBool>,
}

fn rig(config: DictationConfig) -> Rig {
    let events = Arc::new(Mutex::new(Vec::new()));
    let mic_tx: Arc<Mutex<Option<Sender<Vec<f32>>>>> = Arc::new(Mutex::new(None));
    let loads = Arc::new(AtomicUsize::new(0));
    let starts = Arc::new(AtomicUsize::new(0));
    let stops = Arc::new(AtomicUsize::new(0));
    let text = Arc::new(Mutex::new("Wie spät ist es?".to_string()));
    let speaker = Arc::new(VirtualSpeaker::start(16_000).unwrap());
    let allowed = Arc::new(AtomicBool::new(true));
    let loading = Arc::new(Mutex::new(()));
    let model = Arc::new(Mutex::new(()));
    let broken = Arc::new(AtomicBool::new(false));

    let factory: PartsFactory = {
        let (loading, model, broken) = (loading.clone(), model.clone(), broken.clone());
        let (mic_tx, loads, starts, stops, text) = (
            mic_tx.clone(),
            loads.clone(),
            starts.clone(),
            stops.clone(),
            text.clone(),
        );
        Box::new(move || {
            loads.fetch_add(1, Ordering::SeqCst);
            drop(loading.lock().unwrap());
            let (tx, rx) = mpsc::channel();
            *mic_tx.lock().unwrap() = Some(tx);
            Ok(EngineParts {
                capture: Box::new(ChannelMic {
                    rx,
                    started: false,
                    starts: starts.clone(),
                    stops: stops.clone(),
                }),
                playback: speaker.sink(),
                vad: Box::new(EnergyVad::new()),
                recognizer: {
                    let (model, broken, text) = (model.clone(), broken.clone(), text.clone());
                    Box::new(Deferred::new("scripted", move || {
                        drop(model.lock().unwrap());
                        if broken.load(Ordering::SeqCst) {
                            return Err(VoiceError::Model("broken file".into()));
                        }
                        Ok(Box::new(Scripted(text.clone())))
                    }))
                },
                synthesizer: None,
            })
        })
    };
    let sink: EventSink = {
        let events = events.clone();
        Arc::new(move |e| events.lock().unwrap().push(e))
    };
    let permit: Permit = {
        let allowed = allowed.clone();
        Box::new(move || {
            if allowed.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err(VoiceError::NotAllowed("stopped".into()))
            }
        })
    };
    Rig {
        dict: Dictation::new(factory, permit, sink, config),
        events,
        mic_tx,
        loads,
        starts,
        stops,
        text,
        allowed,
        loading,
        model,
        broken,
    }
}

impl Rig {
    /// Sends `ms` of audio in real time (10 ms frames). `amp` 0 = silence.
    fn feed(&self, ms: u64, amp: f32) {
        let tx = self.mic_tx.lock().unwrap().clone().expect("microphone");
        let mut phase = 0.0f32;
        for _ in 0..ms / 10 {
            let f: Vec<f32> = (0..160)
                .map(|_| {
                    phase += 0.35;
                    amp * (phase.sin() + 0.5 * (phase * 2.3).sin())
                })
                .collect();
            let _ = tx.send(f);
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_for(&self, f: impl Fn(&[VoiceEvent]) -> bool) -> bool {
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end {
            if f(&self.events.lock().unwrap()) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    fn transcripts(&self) -> Vec<String> {
        self.events
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| match e {
                VoiceEvent::Transcript { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    fn wait_microphone_closed(&self) {
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end {
            if self.starts.load(Ordering::SeqCst) == self.stops.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the microphone is still open");
    }

    fn wait_idle(&self) {
        let end = Instant::now() + PATIENCE;
        while Instant::now() < end {
            if self.dict.status().state == DictationState::Idle {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("did not return to idle: {:?}", self.dict.status());
    }
}

fn has_state(events: &[VoiceEvent], s: DictationState) -> bool {
    events
        .iter()
        .any(|e| matches!(e, VoiceEvent::State { state } if *state == s))
}

#[test]
fn nothing_is_loaded_and_the_microphone_stays_closed_until_the_first_recording() {
    let r = rig(DictationConfig::default());
    assert_eq!(r.loads.load(Ordering::SeqCst), 0);
    assert_eq!(r.starts.load(Ordering::SeqCst), 0);
    let s = r.dict.status();
    assert!(!s.loaded);
    assert_eq!(s.state, DictationState::Idle);
}

#[test]
fn click_starts_and_the_next_click_delivers_the_text() {
    let r = rig(DictationConfig::default());
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| has_state(e, DictationState::Listening)));
    assert_eq!(r.dict.status().source, Some(Source::Click));
    r.feed(900, 0.3);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
    assert_eq!(r.transcripts(), vec!["Wie spät ist es?".to_string()]);
    r.wait_idle();
    assert!(r.dict.status().loaded, "the engine stays loaded");
    let events = r.events.lock().unwrap().clone();
    assert!(has_state(&events, DictationState::Transcribing));
    assert!(
        events
            .iter()
            .any(|e| matches!(e, VoiceEvent::Level { db } if *db > -60.0)),
        "level events while recording: {events:?}"
    );
    // The microphone is closed again after the recording.
    let end = Instant::now() + PATIENCE;
    while Instant::now() < end && r.stops.load(Ordering::SeqCst) == 0 {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(r.starts.load(Ordering::SeqCst), 1);
    assert_eq!(r.stops.load(Ordering::SeqCst), 1);
}

#[test]
fn spoken_commands_are_dictated_not_executed() {
    let r = rig(DictationConfig::default());
    *r.text.lock().unwrap() = "Lauter".into();
    r.dict.toggle().unwrap();
    r.feed(900, 0.3);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
    assert_eq!(r.transcripts(), vec!["Lauter".to_string()]);
}

#[test]
fn holding_a_key_records_and_releasing_it_delivers() {
    let r = rig(DictationConfig::default());
    r.dict.key_down().unwrap();
    assert!(r.wait_for(|e| has_state(e, DictationState::Listening)));
    assert_eq!(r.dict.status().source, Some(Source::Key));
    r.feed(900, 0.3);
    r.dict.key_up();
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
    assert_eq!(r.transcripts().len(), 1);
}

#[test]
fn a_key_neither_starts_over_nor_ends_a_click_recording() {
    let r = rig(DictationConfig::default());
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| has_state(e, DictationState::Listening)));
    r.dict.key_down().unwrap();
    r.dict.key_up();
    assert_eq!(r.dict.status().state, DictationState::Listening);
    assert_eq!(r.dict.status().source, Some(Source::Click));
    r.feed(900, 0.3);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
    assert_eq!(r.transcripts().len(), 1);
}

#[test]
fn a_click_while_a_key_recording_runs_does_not_stop_it() {
    let r = rig(DictationConfig::default());
    r.dict.key_down().unwrap();
    assert!(r.wait_for(|e| has_state(e, DictationState::Listening)));
    r.dict.toggle().unwrap();
    assert_eq!(r.dict.status().state, DictationState::Listening);
    r.feed(900, 0.3);
    r.dict.key_up();
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
}

#[test]
fn cancel_discards_the_recording() {
    let r = rig(DictationConfig::default());
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| has_state(e, DictationState::Listening)));
    r.feed(900, 0.3);
    r.dict.cancel();
    assert_eq!(r.dict.status().state, DictationState::Idle);
    std::thread::sleep(Duration::from_millis(800));
    assert!(r.transcripts().is_empty(), "{:?}", r.events.lock().unwrap());
    // It can record again afterwards.
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| {
        e.iter()
            .filter(
                |x| matches!(x, VoiceEvent::State { state } if *state == DictationState::Listening),
            )
            .count()
            >= 2
    }));
    r.feed(900, 0.3);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
}

#[test]
fn silence_gives_no_text() {
    let r = rig(DictationConfig::default());
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| has_state(e, DictationState::Listening)));
    r.feed(600, 0.0);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::NoSpeech))));
    assert!(r.transcripts().is_empty());
    r.wait_idle();
}

#[test]
fn a_forgotten_click_recording_stops_by_itself() {
    let r = rig(DictationConfig {
        max_recording_ms: 2_000,
        ..DictationConfig::default()
    });
    r.dict.toggle().unwrap();
    r.feed(900, 0.3);
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::AutoStopped))));
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
    r.wait_idle();
}

#[test]
fn a_key_whose_release_got_lost_stops_by_itself() {
    let r = rig(DictationConfig {
        max_recording_ms: 700,
        ..DictationConfig::default()
    });
    r.dict.key_down().unwrap();
    r.feed(1200, 0.3);
    r.wait_idle();
    r.wait_microphone_closed();
    let auto = |e: &VoiceEvent| matches!(e, VoiceEvent::AutoStopped);
    let reports = r.events.lock().unwrap().iter().filter(|e| auto(e)).count();
    assert_eq!(reports, 1, "reported once");
    r.dict.key_up();
    assert_eq!(r.dict.status().state, DictationState::Idle);
}

#[test]
fn without_permission_nothing_is_loaded_and_the_microphone_stays_closed() {
    let r = rig(DictationConfig::default());
    r.allowed.store(false, Ordering::SeqCst);
    assert!(matches!(r.dict.toggle(), Err(VoiceError::NotAllowed(_))));
    assert!(matches!(r.dict.key_down(), Err(VoiceError::NotAllowed(_))));
    assert_eq!(r.loads.load(Ordering::SeqCst), 0);
    assert_eq!(r.dict.status().state, DictationState::Idle);
    r.allowed.store(true, Ordering::SeqCst);
    r.dict.toggle().unwrap();
    assert_eq!(r.dict.status().state, DictationState::Listening);
}

/// Loading takes seconds: a stop or `Esc` in that time must not be forgotten.
fn stopped_while_loading(stop: impl Fn(&Rig)) -> (Rig, Result<()>) {
    let r = rig(DictationConfig::default());
    let result = std::thread::scope(|s| {
        let models = r.loading.lock().unwrap();
        let start = s.spawn(|| r.dict.toggle());
        while r.loads.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        stop(&r);
        drop(models);
        start.join().unwrap()
    });
    // Long enough for the engine to open the microphone if it were told to.
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(r.dict.status().state, DictationState::Idle);
    assert_eq!(r.starts.load(Ordering::SeqCst), 0, "the microphone opened");
    (r, result)
}

#[test]
fn a_cancel_while_models_load_prevents_the_recording() {
    let (r, result) = stopped_while_loading(|r| r.dict.cancel());
    assert!(result.is_ok());
    r.dict.toggle().unwrap();
    assert_eq!(r.dict.status().state, DictationState::Listening);
}

#[test]
fn what_is_said_while_the_recognizer_loads_is_kept() {
    let r = rig(DictationConfig::default());
    let model = r.model.lock().unwrap();
    r.dict.key_down().unwrap();
    assert_eq!(r.dict.status().state, DictationState::Listening);
    r.feed(900, 0.3);
    r.dict.key_up();
    std::thread::sleep(Duration::from_millis(300));
    assert!(r.transcripts().is_empty());
    drop(model);
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
    assert_eq!(r.transcripts(), ["Wie spät ist es?"]);
}

#[test]
fn a_cancel_while_the_recognizer_loads_closes_the_microphone_and_gives_no_text() {
    let r = rig(DictationConfig::default());
    let model = r.model.lock().unwrap();
    r.dict.toggle().unwrap();
    r.feed(900, 0.3);
    r.dict.cancel();
    r.wait_microphone_closed();
    drop(model);
    std::thread::sleep(Duration::from_millis(300));
    assert!(r.transcripts().is_empty());
}

#[test]
fn a_recognizer_that_does_not_load_ends_the_recording_and_is_tried_again() {
    let r = rig(DictationConfig::default());
    r.broken.store(true, Ordering::SeqCst);
    r.dict.toggle().unwrap();
    r.feed(1500, 0.3);
    r.wait_idle();
    r.wait_microphone_closed();
    let errors = |e: &[VoiceEvent]| {
        let error = |x: &&VoiceEvent| matches!(x, VoiceEvent::Error { .. });
        e.iter().filter(error).count()
    };
    assert_eq!(errors(&r.events.lock().unwrap()), 1);

    r.broken.store(false, Ordering::SeqCst);
    r.dict.toggle().unwrap();
    r.feed(900, 0.3);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
}

#[test]
fn losing_the_permission_while_models_load_prevents_the_recording() {
    let (_, result) = stopped_while_loading(|r| r.allowed.store(false, Ordering::SeqCst));
    assert!(matches!(result, Err(VoiceError::NotAllowed(_))));
}

/// The last state the UI and the Dot hear about must match the microphone, wherever a cancel
/// lands during the start.
#[test]
fn a_cancel_during_the_start_leaves_the_microphone_closed() {
    let r = rig(DictationConfig::default());
    r.dict.toggle().unwrap();
    r.dict.cancel();
    for i in 0..60u64 {
        std::thread::scope(|s| {
            s.spawn(|| r.dict.toggle().unwrap());
            s.spawn(|| {
                std::thread::sleep(Duration::from_micros(i * 7));
                r.dict.cancel();
            });
        });
        // The cancel may have come first; end what is still running.
        r.dict.cancel();
        let idle = |e: &[VoiceEvent]| {
            let last = e.iter().rev().find_map(|e| match e {
                VoiceEvent::State { state } => Some(*state),
                _ => None,
            });
            last == Some(DictationState::Idle)
        };
        assert!(r.wait_for(idle), "round {i}");
        r.wait_idle();
        r.wait_microphone_closed();
    }
}

#[test]
fn unloading_releases_the_engine_and_the_next_recording_loads_again() {
    let r = rig(DictationConfig::default());
    r.dict.toggle().unwrap();
    r.feed(500, 0.3);
    r.dict.cancel();
    assert!(r.dict.status().loaded);
    r.dict.unload();
    assert!(!r.dict.status().loaded);
    assert_eq!(r.loads.load(Ordering::SeqCst), 1);
    r.dict.toggle().unwrap();
    assert_eq!(r.loads.load(Ordering::SeqCst), 2);
    assert!(r.wait_for(|e| {
        e.iter()
            .filter(
                |x| matches!(x, VoiceEvent::State { state } if *state == DictationState::Listening),
            )
            .count()
            >= 2
    }));
    r.feed(900, 0.3);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(|e| e.iter().any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
}

#[test]
fn unused_models_are_released_but_never_from_under_a_recording() {
    let r = rig(DictationConfig::default());
    std::thread::scope(|s| {
        let models = r.loading.lock().unwrap();
        let start = s.spawn(|| r.dict.toggle());
        while r.loads.load(Ordering::SeqCst) == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!r.dict.unload_if_unused(), "a recording is about to start");
        drop(models);
        start.join().unwrap().unwrap();
    });
    assert!(!r.dict.unload_if_unused(), "a recording runs");
    assert_eq!(r.dict.status().state, DictationState::Listening);
    r.dict.cancel();
    assert!(r.dict.unload_if_unused());
    assert!(!r.dict.status().loaded);
}

#[test]
fn a_failing_load_is_reported_and_leaves_dictation_usable() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let factory: PartsFactory = {
        let calls = calls.clone();
        Box::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(VoiceError::Unsupported("models are missing".into()))
        })
    };
    let sink: EventSink = {
        let events = events.clone();
        Arc::new(move |e| events.lock().unwrap().push(e))
    };
    let d = Dictation::new(
        factory,
        Box::new(|| Ok(())),
        sink,
        DictationConfig::default(),
    );
    assert!(d.toggle().is_err());
    assert_eq!(d.status().state, DictationState::Idle);
    assert!(d.toggle().is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2, "no stuck state");
    assert!(events.lock().unwrap().is_empty());
}
