//! Tests against real models. They run only when `SKY_VOICE_MODEL_DIR` points at a directory
//! with the extracted model folders (see docs/VOICE.md, "Fetching models"); otherwise each test
//! prints a note and passes without checking anything, so CI without models stays green.
#![cfg(feature = "sherpa")]

use sky_voice::metrics::wer;
use sky_voice::sherpa::*;
use sky_voice::stt::{Recognizer, StreamingConfig, StreamingTranscriber};
use sky_voice::tts::{SpeakOptions, Synthesizer};
use sky_voice::types::Language;
use sky_voice::vad::Vad;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn models() -> Option<PathBuf> {
    match std::env::var_os("SKY_VOICE_MODEL_DIR") {
        Some(d) => Some(PathBuf::from(d)),
        None => {
            eprintln!("SKY_VOICE_MODEL_DIR not set: skipping model test");
            None
        }
    }
}

fn read_wav(path: &std::path::Path) -> Vec<f32> {
    let w = sherpa_onnx::Wave::read(path.to_str().unwrap()).expect("wav");
    sky_voice::audio::resample_oneshot(w.samples(), w.sample_rate() as u32, 16_000).unwrap()
}

#[test]
fn whisper_tiny_transcribes_english_reference() {
    let Some(d) = models() else { return };
    let dir = d.join("sherpa-onnx-whisper-tiny");
    let mut r = SherpaRecognizer::load(
        &dir,
        &RecognizerKind::Whisper {
            prefix: "tiny".into(),
            int8: true,
        },
        2,
    )
    .unwrap();
    let audio = read_wav(&dir.join("test_wavs/0.wav"));
    let t = r.transcribe(&audio, &Language::English).unwrap();
    let reference = "AFTER EARLY NIGHTFALL THE YELLOW LAMPS WOULD LIGHT UP HERE AND THERE THE SQUALID QUARTER OF THE BROTHELS";
    let e = wer(reference, &t.text);
    eprintln!(
        "tiny: {:?} wer={e:.3} decode={}ms audio={}ms",
        t.text, t.decode_ms, t.audio_ms
    );
    assert!(e < 0.3, "WER {e}");
}

#[test]
fn parakeet_transcribes_german_and_english() {
    let Some(d) = models() else { return };
    let dir = d.join("sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8");
    let mut r = SherpaRecognizer::load(&dir, &RecognizerKind::Parakeet, 4).unwrap();
    let de = read_wav(&dir.join("test_wavs/de.wav"));
    let t = r.transcribe(&de, &Language::German).unwrap();
    eprintln!("parakeet de: {:?} ({} ms)", t.text, t.decode_ms);
    assert!(wer("Alles hat ein Ende, nur die Wurst hat zwei.", &t.text) < 0.3);
    let en = read_wav(&dir.join("test_wavs/en.wav"));
    let t = r.transcribe(&en, &Language::English).unwrap();
    eprintln!("parakeet en: {:?} ({} ms)", t.text, t.decode_ms);
    assert!(!t.text.is_empty());
}

/// Longer than one segment: every repetition must be in the text, wherever the cuts fall.
#[test]
fn long_dictation_is_transcribed_completely() {
    let Some(d) = models() else { return };
    let dir = d.join("sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8");
    let rec = SherpaRecognizer::load(&dir, &RecognizerKind::Parakeet, 4).unwrap();
    let mut sentence = read_wav(&dir.join("test_wavs/de.wav"));
    sentence.resize(sentence.len() + 8_000, 0.0);
    let audio = sentence.repeat(25);
    let mut t = StreamingTranscriber::new(rec, StreamingConfig::default(), Language::German);
    t.begin(&[]);
    for piece in audio.chunks(32_000) {
        t.push(piece).unwrap();
    }
    let f = t.finish().unwrap();
    eprintln!("{} s: {:?} ({} ms)", f.audio_ms / 1000, f.text, f.decode_ms);
    assert!(f.audio_ms > 60_000);
    assert_eq!(f.text.matches("Wurst").count(), 25);
}

#[test]
fn silero_vad_flags_speech_but_not_silence() {
    let Some(d) = models() else { return };
    let model = d.join("silero_vad.onnx");
    let mut v = SileroVad::load(&model, 0.5, 100).unwrap();
    let speech = read_wav(&d.join("sherpa-onnx-whisper-tiny/test_wavs/0.wav"));
    let mut audio = vec![0.0f32; 16_000];
    audio.extend(&speech);
    audio.extend(vec![0.0f32; 16_000]);
    let flags: Vec<bool> = audio
        .as_chunks::<160>()
        .0
        .iter()
        .map(|f| v.process(f).unwrap())
        .collect();
    let silence_start = flags[..90].iter().filter(|b| **b).count();
    let during = flags[100..100 + speech.len() / 160 - 100]
        .iter()
        .filter(|b| **b)
        .count();
    let after = flags[flags.len() - 60..].iter().filter(|b| **b).count();
    eprintln!(
        "vad: silence-before={silence_start} during={during}/{} after={after}",
        speech.len() / 160 - 100
    );
    assert_eq!(silence_start, 0);
    assert!(during as f64 > 0.8 * (speech.len() / 160 - 100) as f64);
    assert_eq!(after, 0);
}

fn collect(synth: &mut SherpaSynth, text: &str, opts: &SpeakOptions) -> (Vec<f32>, usize, usize) {
    let buf = Arc::new(Mutex::new(Vec::<f32>::new()));
    let chunks = Arc::new(Mutex::new(0usize));
    let (b, c) = (buf.clone(), chunks.clone());
    let n = synth
        .synthesize(
            text,
            opts,
            Box::new(move |s| {
                b.lock().unwrap().extend_from_slice(s);
                *c.lock().unwrap() += 1;
                true
            }),
        )
        .unwrap();
    let out = buf.lock().unwrap().clone();
    let ch = *chunks.lock().unwrap();
    (out, n, ch)
}

#[test]
fn piper_german_round_trip_through_whisper() {
    let Some(d) = models() else { return };
    if !sky_voice::tts::EspeakPhonemizer::available("espeak-ng") {
        eprintln!("espeak-ng missing: skipping Piper test");
        return;
    }
    let dir = d.join("vits-piper-de_DE-thorsten-medium");
    let kind = SynthKind::Piper {
        onnx: "de_DE-thorsten-medium.onnx".into(),
        espeak_voice: "de".into(),
        espeak_program: "espeak-ng".into(),
        language: "de-DE".into(),
    };
    let mut s = SherpaSynth::load(&dir, &kind, "piper-de_DE-thorsten-medium", 2).unwrap();
    let text = "Das Wetter ist heute schön und die Sonne scheint. Wie kann ich dir helfen?";
    let (samples, n, chunks) = collect(&mut s, text, &SpeakOptions::default());
    let secs = samples.len() as f32 / s.sample_rate() as f32;
    eprintln!(
        "piper: {} samples ({secs:.2}s), reported {n}, {chunks} chunks, rate {}",
        samples.len(),
        s.sample_rate()
    );
    assert!(secs > 3.0 && secs < 9.0, "implausible duration {secs}");
    // Speed: faster speech is shorter.
    let (fast, _, _) = collect(
        &mut s,
        text,
        &SpeakOptions {
            speed: 1.5,
            ..Default::default()
        },
    );
    assert!(
        (fast.len() as f32) < samples.len() as f32 * 0.9,
        "speed 1.5 not shorter: {} vs {}",
        fast.len(),
        samples.len()
    );
    // Round trip through an independent recognizer.
    let audio16 = sky_voice::audio::resample_oneshot(&samples, s.sample_rate(), 16_000).unwrap();
    let pdir = d.join("sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8");
    let mut r = SherpaRecognizer::load(&pdir, &RecognizerKind::Parakeet, 4).unwrap();
    let t = r.transcribe(&audio16, &Language::German).unwrap();
    let e = wer(text, &t.text);
    eprintln!("round trip: {:?} wer={e:.3}", t.text);
    assert!(e < 0.25, "WER {e}");
}

#[test]
fn synthesis_stops_early_when_sink_declines() {
    let Some(d) = models() else { return };
    if !sky_voice::tts::EspeakPhonemizer::available("espeak-ng") {
        return;
    }
    let dir = d.join("vits-piper-de_DE-thorsten-medium");
    let kind = SynthKind::Piper {
        onnx: "de_DE-thorsten-medium.onnx".into(),
        espeak_voice: "de".into(),
        espeak_program: "espeak-ng".into(),
        language: "de-DE".into(),
    };
    let mut s = SherpaSynth::load(&dir, &kind, "piper-de_DE-thorsten-medium", 2).unwrap();
    let calls = Arc::new(Mutex::new(0));
    let c = calls.clone();
    let _ = s.synthesize(
        "Das ist ein langer Satz, der in mehreren Teilen erzeugt wird, damit der Abbruch greifen kann.",
        &SpeakOptions::default(),
        Box::new(move |_| {
            *c.lock().unwrap() += 1;
            false
        }),
    );
    assert_eq!(
        *calls.lock().unwrap(),
        1,
        "sink must not be called again after returning false"
    );
}

#[test]
fn kokoro_english_voice_speaks() {
    let Some(d) = models() else { return };
    let dir = d.join("kokoro-multi-lang-v1_0");
    let mut s = SherpaSynth::load(&dir, &SynthKind::Kokoro, "kokoro-multi-lang-v1_0", 4).unwrap();
    assert!(s.voices().len() >= 20);
    let voice = s
        .voices()
        .into_iter()
        .find(|v| v.name == "af_heart")
        .unwrap();
    let text = "Hello, I am Sky. How can I help you today?";
    let (samples, _, _) = collect(
        &mut s,
        text,
        &SpeakOptions {
            speaker: voice.speaker,
            speed: 1.0,
        },
    );
    let secs = samples.len() as f32 / s.sample_rate() as f32;
    eprintln!("kokoro: {secs:.2}s at {} Hz", s.sample_rate());
    assert!(secs > 1.5 && secs < 8.0);
    let audio16 = sky_voice::audio::resample_oneshot(&samples, s.sample_rate(), 16_000).unwrap();
    let mut r = SherpaRecognizer::load(
        &d.join("sherpa-onnx-whisper-small"),
        &RecognizerKind::Whisper {
            prefix: "small".into(),
            int8: true,
        },
        4,
    )
    .unwrap();
    let t = r.transcribe(&audio16, &Language::English).unwrap();
    let e = wer(text, &t.text);
    eprintln!("kokoro round trip: {:?} wer={e:.3}", t.text);
    assert!(e < 0.25);
}
