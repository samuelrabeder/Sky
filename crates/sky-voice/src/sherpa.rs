//! sherpa-onnx backend (Apache-2.0): Whisper and Parakeet recognizers, Silero VAD, Piper and
//! Kokoro synthesizers, all running locally through ONNX Runtime on the CPU.
//!
//! sherpa-onnx 2.x no longer links eSpeak NG, so Piper voices get their phonemes from an
//! external `espeak-ng` program (see [`crate::tts::EspeakPhonemizer`]).

use crate::audio::rms;
use crate::error::{Result, VoiceError};
use crate::stt::Recognizer;
use crate::tts::{clamp_speed, ChunkSink, EspeakPhonemizer, SpeakOptions, Synthesizer, Voice};
use crate::types::{Language, Transcript, PIPELINE_RATE};
use crate::vad::Vad;
use sherpa_onnx as sh;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn path_str(p: &Path) -> Result<String> {
    if !p.exists() {
        return Err(VoiceError::Model(format!(
            "missing model file {}",
            p.display()
        )));
    }
    p.to_str()
        .map(str::to_string)
        .ok_or_else(|| VoiceError::Model(format!("non-UTF-8 path {}", p.display())))
}

/// Recognizer families shipped by the model catalog.
#[derive(Debug, Clone)]
pub enum RecognizerKind {
    /// OpenAI Whisper exported by sherpa-onnx. `prefix` is the file prefix (`tiny`, `base`, `small`...).
    Whisper {
        /// File name prefix inside the model directory.
        prefix: String,
        /// Use the int8-quantized files.
        int8: bool,
    },
    /// NVIDIA Parakeet TDT (NeMo transducer, int8).
    Parakeet,
}

/// Local speech recognizer.
pub struct SherpaRecognizer {
    rec: sh::OfflineRecognizer,
    name: String,
    whisper: bool,
}

impl SherpaRecognizer {
    /// Loads a model from `dir`. `threads` is the number of CPU threads for inference.
    pub fn load(dir: &Path, kind: &RecognizerKind, threads: i32) -> Result<Self> {
        let mut c = sh::OfflineRecognizerConfig::default();
        c.model_config.num_threads = threads.max(1);
        let (name, whisper) = match kind {
            RecognizerKind::Whisper { prefix, int8 } => {
                let suffix = if *int8 { ".int8.onnx" } else { ".onnx" };
                c.model_config.whisper = sh::OfflineWhisperModelConfig {
                    encoder: Some(path_str(&dir.join(format!("{prefix}-encoder{suffix}")))?),
                    decoder: Some(path_str(&dir.join(format!("{prefix}-decoder{suffix}")))?),
                    language: Some(String::new()),
                    task: Some("transcribe".into()),
                    tail_paddings: -1,
                    ..Default::default()
                };
                c.model_config.tokens = Some(path_str(&dir.join(format!("{prefix}-tokens.txt")))?);
                (
                    format!("whisper-{prefix}{}", if *int8 { "-int8" } else { "" }),
                    true,
                )
            }
            RecognizerKind::Parakeet => {
                c.model_config.transducer = sh::OfflineTransducerModelConfig {
                    encoder: Some(path_str(&dir.join("encoder.int8.onnx"))?),
                    decoder: Some(path_str(&dir.join("decoder.int8.onnx"))?),
                    joiner: Some(path_str(&dir.join("joiner.int8.onnx"))?),
                };
                c.model_config.tokens = Some(path_str(&dir.join("tokens.txt"))?);
                c.model_config.model_type = Some("nemo_transducer".into());
                ("parakeet-tdt-0.6b-v3-int8".to_string(), false)
            }
        };
        let rec = sh::OfflineRecognizer::create(&c).ok_or_else(|| {
            VoiceError::Model(format!("cannot load recognizer from {}", dir.display()))
        })?;
        Ok(Self { rec, name, whisper })
    }
}

impl Recognizer for SherpaRecognizer {
    fn name(&self) -> &str {
        &self.name
    }

    fn transcribe(&mut self, audio: &[f32], language: &Language) -> Result<Transcript> {
        let audio_ms = audio.len() as u64 * 1000 / u64::from(PIPELINE_RATE);
        // Models need a little context; anything under 100 ms is silence for our purposes.
        if audio.len() < PIPELINE_RATE as usize / 10 {
            return Ok(Transcript {
                text: String::new(),
                language: None,
                audio_ms,
                decode_ms: 0,
            });
        }
        let started = Instant::now();
        let stream = self.rec.create_stream();
        if self.whisper {
            stream.set_option("language", language.model_code().unwrap_or(""));
        }
        stream.accept_waveform(PIPELINE_RATE as i32, audio);
        self.rec.decode(&stream);
        let res = stream
            .get_result()
            .ok_or_else(|| VoiceError::Backend("recognizer returned no result".into()))?;
        let text = crate::stt::filter_hallucination(res.text.trim(), rms(audio));
        Ok(Transcript {
            text,
            language: if res.lang.is_empty() {
                None
            } else {
                Some(res.lang)
            },
            audio_ms,
            decode_ms: started.elapsed().as_millis() as u64,
        })
    }
}

/// Silero VAD (MIT) through sherpa-onnx.
pub struct SileroVad {
    vad: sh::VoiceActivityDetector,
    model: PathBuf,
    threshold: f32,
}

impl SileroVad {
    /// Loads `silero_vad.onnx`. `threshold` is the speech probability cut-off (0.5 default);
    /// `hangover_ms` is how long the detector keeps reporting speech after the last voiced window.
    pub fn load(model: &Path, threshold: f32, hangover_ms: u32) -> Result<Self> {
        let vad = Self::create(model, threshold, hangover_ms)?;
        Ok(Self {
            vad,
            model: model.to_path_buf(),
            threshold,
        })
    }

    fn create(model: &Path, threshold: f32, hangover_ms: u32) -> Result<sh::VoiceActivityDetector> {
        let c = sh::VadModelConfig {
            silero_vad: sh::SileroVadModelConfig {
                model: Some(path_str(model)?),
                threshold,
                min_silence_duration: hangover_ms as f32 / 1000.0,
                min_speech_duration: 0.05,
                window_size: 512,
                max_speech_duration: 60.0,
            },
            sample_rate: PIPELINE_RATE as i32,
            num_threads: 1,
            ..Default::default()
        };
        sh::VoiceActivityDetector::create(&c, 30.0)
            .ok_or_else(|| VoiceError::Model("cannot load Silero VAD".into()))
    }
}

impl Vad for SileroVad {
    fn process(&mut self, frame: &[f32]) -> Result<bool> {
        self.vad.accept_waveform(frame);
        let speech = self.vad.detected();
        // Segments are not used (the endpointer works on flags); drop them so memory stays flat.
        while !self.vad.is_empty() {
            self.vad.pop();
        }
        Ok(speech)
    }

    fn reset(&mut self) {
        self.vad.reset();
        let _ = (&self.model, self.threshold);
    }
}

/// Which synthesizer family a model directory contains.
#[derive(Debug, Clone)]
pub enum SynthKind {
    /// Piper VITS voice. `onnx` is the model file name; the espeak voice comes from the model.
    Piper {
        /// Model file name inside the directory.
        onnx: String,
        /// eSpeak voice, e.g. `de`.
        espeak_voice: String,
        /// Path or name of the `espeak-ng` program.
        espeak_program: String,
        /// BCP-47 tag for the voice list.
        language: String,
    },
    /// Kokoro multi-language model with English lexicons.
    Kokoro,
}

/// Local speech synthesizer.
pub struct SherpaSynth {
    tts: sh::OfflineTts,
    name: String,
    model_id: String,
    phonemizer: Option<EspeakPhonemizer>,
    voices: Vec<Voice>,
}

/// Speaker names of Kokoro v1.0 in speaker-id order (the model's `speaker_names` metadata).
const KOKORO_SPEAKERS: &[&str] = &[
    "af_alloy",
    "af_aoede",
    "af_bella",
    "af_heart",
    "af_jessica",
    "af_kore",
    "af_nicole",
    "af_nova",
    "af_river",
    "af_sarah",
    "af_sky",
    "am_adam",
    "am_echo",
    "am_eric",
    "am_fenrir",
    "am_liam",
    "am_michael",
    "am_onyx",
    "am_puck",
    "am_santa",
    "bf_alice",
    "bf_emma",
    "bf_isabella",
    "bf_lily",
    "bm_daniel",
    "bm_fable",
    "bm_george",
    "bm_lewis",
    "ef_dora",
    "em_alex",
    "ff_siwis",
    "hf_alpha",
    "hf_beta",
    "hm_omega",
    "hm_psi",
    "if_sara",
    "im_nicola",
    "jf_alpha",
    "jf_gongitsune",
    "jf_nezumi",
    "jf_tebukuro",
    "jm_kumo",
    "pf_dora",
    "pm_alex",
    "pm_santa",
    "zf_xiaobei",
    "zf_xiaoni",
    "zf_xiaoxiao",
    "zf_xiaoyi",
    "zm_yunjian",
    "zm_yunxi",
    "zm_yunxia",
    "zm_yunyang",
];

impl SherpaSynth {
    /// Loads a synthesizer from `dir`.
    pub fn load(dir: &Path, kind: &SynthKind, model_id: &str, threads: i32) -> Result<Self> {
        let mut c = sh::OfflineTtsConfig::default();
        c.model.num_threads = threads.max(1);
        c.max_num_sentences = 1;
        let (name, phonemizer, voices) = match kind {
            SynthKind::Piper {
                onnx,
                espeak_voice,
                espeak_program,
                language,
            } => {
                c.model.vits = sh::OfflineTtsVitsModelConfig {
                    model: Some(path_str(&dir.join(onnx))?),
                    tokens: Some(path_str(&dir.join("tokens.txt"))?),
                    ..Default::default()
                };
                let ph = EspeakPhonemizer::new(espeak_program.clone(), espeak_voice.clone())?;
                let voices = vec![Voice {
                    id: format!("{model_id}/0"),
                    name: model_id.to_string(),
                    language: language.clone(),
                    model_id: model_id.to_string(),
                    speaker: 0,
                }];
                (format!("piper-{model_id}"), Some(ph), voices)
            }
            SynthKind::Kokoro => {
                c.model.kokoro = sh::OfflineTtsKokoroModelConfig {
                    model: Some(path_str(&dir.join("model.onnx"))?),
                    voices: Some(path_str(&dir.join("voices.bin"))?),
                    tokens: Some(path_str(&dir.join("tokens.txt"))?),
                    lexicon: Some(path_str(&dir.join("lexicon-us-en.txt"))?),
                    ..Default::default()
                };
                let voices = KOKORO_SPEAKERS
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| {
                        n.starts_with("af_")
                            || n.starts_with("am_")
                            || n.starts_with("bf_")
                            || n.starts_with("bm_")
                    })
                    .map(|(i, n)| Voice {
                        id: format!("{model_id}/{n}"),
                        name: n.to_string(),
                        language: if n.starts_with('b') { "en-GB" } else { "en-US" }.into(),
                        model_id: model_id.to_string(),
                        speaker: i as i32,
                    })
                    .collect();
                (format!("kokoro-{model_id}"), None, voices)
            }
        };
        let tts = sh::OfflineTts::create(&c).ok_or_else(|| {
            VoiceError::Model(format!("cannot load synthesizer from {}", dir.display()))
        })?;
        Ok(Self {
            tts,
            name,
            model_id: model_id.to_string(),
            phonemizer,
            voices,
        })
    }

    /// Catalog id of the loaded model.
    pub fn model_id(&self) -> &str {
        &self.model_id
    }
}

impl Synthesizer for SherpaSynth {
    fn name(&self) -> &str {
        &self.name
    }

    fn sample_rate(&self) -> u32 {
        self.tts.sample_rate().max(1) as u32
    }

    fn voices(&self) -> Vec<Voice> {
        self.voices.clone()
    }

    fn synthesize(
        &mut self,
        text: &str,
        opts: &SpeakOptions,
        mut sink: ChunkSink,
    ) -> Result<usize> {
        let mut g = sh::GenerationConfig {
            speed: clamp_speed(opts.speed),
            sid: opts.speaker.max(0),
            ..Default::default()
        };
        let input = if let Some(ph) = &self.phonemizer {
            g.phoneme_codepoints = Some(vec![ph.phonemize(text)?]);
            String::new()
        } else {
            text.to_string()
        };
        if g.phoneme_codepoints
            .as_ref()
            .is_some_and(|v| v[0].is_empty())
        {
            return Ok(0);
        }
        let audio = self
            .tts
            .generate_with_config(&input, &g, Some(move |chunk: &[f32], _p: f32| sink(chunk)))
            .ok_or_else(|| VoiceError::Backend("synthesis failed".into()))?;
        Ok(audio.samples().len())
    }
}
