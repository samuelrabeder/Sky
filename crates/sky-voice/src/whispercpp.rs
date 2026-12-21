//! whisper.cpp backend (MIT) through the `whisper-rs` bindings (Unlicense). Same Whisper
//! weights as the sherpa-onnx variant, but GGML files, CPU-optimised kernels and optional
//! GPU back-ends that are selected at build time.

use crate::audio::rms;
use crate::error::{Result, VoiceError};
use crate::stt::{filter_hallucination, Recognizer};
use crate::types::{Language, Transcript, PIPELINE_RATE};
use std::path::Path;
use std::time::Instant;
use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

/// Whisper recognizer running on whisper.cpp.
pub struct WhisperCppRecognizer {
    ctx: WhisperContext,
    name: String,
    threads: i32,
}

impl WhisperCppRecognizer {
    /// Loads a GGML model file such as `ggml-small.bin`.
    pub fn load(model: &Path, threads: i32) -> Result<Self> {
        if !model.exists() {
            return Err(VoiceError::Model(format!(
                "missing model file {}",
                model.display()
            )));
        }
        let path = model
            .to_str()
            .ok_or_else(|| VoiceError::Model("non-UTF-8 model path".into()))?;
        let ctx = WhisperContext::new_with_params(path, WhisperContextParameters::default())
            .map_err(|e| VoiceError::Model(format!("cannot load {}: {e}", model.display())))?;
        let name = format!(
            "whispercpp-{}",
            model
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("model")
        );
        Ok(Self {
            ctx,
            name,
            threads: threads.max(1),
        })
    }
}

impl Recognizer for WhisperCppRecognizer {
    fn name(&self) -> &str {
        &self.name
    }

    fn transcribe(&mut self, audio: &[f32], language: &Language) -> Result<Transcript> {
        let audio_ms = audio.len() as u64 * 1000 / u64::from(PIPELINE_RATE);
        if audio.len() < PIPELINE_RATE as usize / 10 {
            return Ok(Transcript {
                text: String::new(),
                language: None,
                audio_ms,
                decode_ms: 0,
            });
        }
        let started = Instant::now();
        let mut state = self
            .ctx
            .create_state()
            .map_err(|e| VoiceError::Backend(format!("whisper state: {e}")))?;
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(self.threads);
        params.set_language(language.model_code());
        params.set_translate(false);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        params.set_no_context(true);
        state
            .full(params, audio)
            .map_err(|e| VoiceError::Backend(format!("whisper.cpp: {e}")))?;
        let text: String = state
            .as_iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .join(" ");
        let text = filter_hallucination(text.trim(), rms(audio));
        Ok(Transcript {
            text,
            language: language.model_code().map(str::to_string),
            audio_ms,
            decode_ms: started.elapsed().as_millis() as u64,
        })
    }
}
