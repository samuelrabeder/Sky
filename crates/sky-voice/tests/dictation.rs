//! Dictation controller tests with a scripted recognizer and a virtual microphone. The engine
//! threads, queues and timing are the real ones.

use sky_voice::dictation::{
    Dictation, DictationConfig, DictationState, EventSink, PartsFactory, Source, VoiceEvent,
};
use sky_voice::engine::EngineParts;
use sky_voice::error::Result;
use sky_voice::io::{CaptureEvent, CaptureSource, VirtualSpeaker};
use sky_voice::stt::Recognizer;
use sky_voice::types::{Language, Transcript};
use sky_voice::vad::EnergyVad;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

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
}

fn rig(config: DictationConfig) -> Rig {
    let events = Arc::new(Mutex::new(Vec::new()));
    let mic_tx: Arc<Mutex<Option<Sender<Vec<f32>>>>> = Arc::new(Mutex::new(None));
    let loads = Arc::new(AtomicUsize::new(0));
    let starts = Arc::new(AtomicUsize::new(0));
    let stops = Arc::new(AtomicUsize::new(0));
    let text = Arc::new(Mutex::new("Wie spät ist es?".to_string()));
    let speaker = Arc::new(VirtualSpeaker::start(16_000).unwrap());

    let factory: PartsFactory = {
        let (mic_tx, loads, starts, stops, text) = (
            mic_tx.clone(),
            loads.clone(),
            starts.clone(),
            stops.clone(),
            text.clone(),
        );
        Box::new(move || {
            loads.fetch_add(1, Ordering::SeqCst);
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
                recognizer: Box::new(Scripted(text.clone())),
                synthesizer: None,
            })
        })
    };
    let sink: EventSink = {
        let events = events.clone();
        Arc::new(move |e| events.lock().unwrap().push(e))
    };
    Rig {
        dict: Dictation::new(factory, sink, config),
        events,
        mic_tx,
        loads,
        starts,
        stops,
        text,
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

    fn wait_for(&self, timeout_ms: u64, f: impl Fn(&[VoiceEvent]) -> bool) -> bool {
        let end = Instant::now() + Duration::from_millis(timeout_ms);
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

    fn wait_idle(&self) {
        let end = Instant::now() + Duration::from_secs(5);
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
    assert!(r.wait_for(2000, |e| has_state(e, DictationState::Listening)));
    assert_eq!(r.dict.status().source, Some(Source::Click));
    r.feed(900, 0.3);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(5000, |e| e
        .iter()
        .any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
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
    let end = Instant::now() + Duration::from_secs(2);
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
    assert!(r.wait_for(5000, |e| e
        .iter()
        .any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
    assert_eq!(r.transcripts(), vec!["Lauter".to_string()]);
}

#[test]
fn holding_a_key_records_and_releasing_it_delivers() {
    let r = rig(DictationConfig::default());
    r.dict.key_down().unwrap();
    assert!(r.wait_for(2000, |e| has_state(e, DictationState::Listening)));
    assert_eq!(r.dict.status().source, Some(Source::Key));
    r.feed(900, 0.3);
    r.dict.key_up();
    assert!(r.wait_for(5000, |e| e
        .iter()
        .any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
    assert_eq!(r.transcripts().len(), 1);
}

#[test]
fn a_key_neither_starts_over_nor_ends_a_click_recording() {
    let r = rig(DictationConfig::default());
    r.dict.toggle().unwrap();
    assert!(r.wait_for(2000, |e| has_state(e, DictationState::Listening)));
    r.dict.key_down().unwrap();
    r.dict.key_up();
    assert_eq!(r.dict.status().state, DictationState::Listening);
    assert_eq!(r.dict.status().source, Some(Source::Click));
    r.feed(900, 0.3);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(5000, |e| e
        .iter()
        .any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
    assert_eq!(r.transcripts().len(), 1);
}

#[test]
fn a_click_while_a_key_recording_runs_does_not_stop_it() {
    let r = rig(DictationConfig::default());
    r.dict.key_down().unwrap();
    assert!(r.wait_for(2000, |e| has_state(e, DictationState::Listening)));
    r.dict.toggle().unwrap();
    assert_eq!(r.dict.status().state, DictationState::Listening);
    r.feed(900, 0.3);
    r.dict.key_up();
    assert!(r.wait_for(5000, |e| e
        .iter()
        .any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
}

#[test]
fn cancel_discards_the_recording() {
    let r = rig(DictationConfig::default());
    r.dict.toggle().unwrap();
    assert!(r.wait_for(2000, |e| has_state(e, DictationState::Listening)));
    r.feed(900, 0.3);
    r.dict.cancel();
    assert_eq!(r.dict.status().state, DictationState::Idle);
    std::thread::sleep(Duration::from_millis(800));
    assert!(r.transcripts().is_empty(), "{:?}", r.events.lock().unwrap());
    // It can record again afterwards.
    r.dict.toggle().unwrap();
    assert!(r.wait_for(2000, |e| {
        e.iter()
            .filter(
                |x| matches!(x, VoiceEvent::State { state } if *state == DictationState::Listening),
            )
            .count()
            >= 2
    }));
    r.feed(900, 0.3);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(5000, |e| e
        .iter()
        .any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
}

#[test]
fn silence_gives_no_text() {
    let r = rig(DictationConfig::default());
    r.dict.toggle().unwrap();
    assert!(r.wait_for(2000, |e| has_state(e, DictationState::Listening)));
    r.feed(600, 0.0);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(5000, |e| e
        .iter()
        .any(|x| matches!(x, VoiceEvent::NoSpeech))));
    assert!(r.transcripts().is_empty());
    r.wait_idle();
}

#[test]
fn a_forgotten_click_recording_stops_by_itself() {
    let r = rig(DictationConfig {
        max_click_ms: 700,
        ..DictationConfig::default()
    });
    r.dict.toggle().unwrap();
    r.feed(900, 0.3);
    assert!(r.wait_for(5000, |e| e
        .iter()
        .any(|x| matches!(x, VoiceEvent::AutoStopped))));
    assert!(r.wait_for(5000, |e| e
        .iter()
        .any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
    r.wait_idle();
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
    assert!(r.wait_for(2000, |e| {
        e.iter()
            .filter(
                |x| matches!(x, VoiceEvent::State { state } if *state == DictationState::Listening),
            )
            .count()
            >= 2
    }));
    r.feed(900, 0.3);
    r.dict.toggle().unwrap();
    assert!(r.wait_for(5000, |e| e
        .iter()
        .any(|x| matches!(x, VoiceEvent::Transcript { .. }))));
}

#[test]
fn a_failing_load_is_reported_and_leaves_dictation_usable() {
    let events = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(AtomicUsize::new(0));
    let factory: PartsFactory = {
        let calls = calls.clone();
        Box::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(sky_voice::error::VoiceError::Unsupported(
                "models are missing".into(),
            ))
        })
    };
    let sink: EventSink = {
        let events = events.clone();
        Arc::new(move |e| events.lock().unwrap().push(e))
    };
    let d = Dictation::new(factory, sink, DictationConfig::default());
    assert!(d.toggle().is_err());
    assert_eq!(d.status().state, DictationState::Idle);
    assert!(d.toggle().is_err());
    assert_eq!(calls.load(Ordering::SeqCst), 2, "no stuck state");
    assert!(events.lock().unwrap().is_empty());
}
