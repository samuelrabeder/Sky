//! The models and devices dictation uses on this computer.
//!
//! Dictation needs a voice activity detector and a recognizer, both from sherpa-onnx, and the
//! default microphone. The model files are not part of the app: they are placed in one folder
//! (see `docs/VOICE.md`, "Fetching models") and this module checks and loads them.
//! [`missing_files`] works in every build; [`parts`] needs the `audio-io` and `sherpa` features.

use std::path::{Path, PathBuf};

/// Folder of the recognizer inside the models folder (Parakeet TDT 0.6b v3, int8).
pub const RECOGNIZER_DIR: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
/// File name of the Silero voice activity detector inside the models folder.
pub const VAD_FILE: &str = "silero_vad.onnx";
const RECOGNIZER_FILES: [&str; 4] = [
    "encoder.int8.onnx",
    "decoder.int8.onnx",
    "joiner.int8.onnx",
    "tokens.txt",
];

/// Names (relative to `models`) of the files dictation needs and that are not there. Empty when
/// everything is present. Only names are returned, never absolute paths.
pub fn missing_files(models: &Path) -> Vec<String> {
    let mut missing = Vec::new();
    if !models.join(VAD_FILE).is_file() {
        missing.push(VAD_FILE.to_owned());
    }
    for f in RECOGNIZER_FILES {
        let rel: PathBuf = [RECOGNIZER_DIR, f].iter().collect();
        if !models.join(&rel).is_file() {
            missing.push(rel.to_string_lossy().into_owned());
        }
    }
    missing
}

/// Builds the engine parts for dictation: default microphone, Silero VAD, Parakeet. Nothing is
/// played back, so the playback queue has no device behind it.
#[cfg(all(feature = "audio-io", feature = "sherpa"))]
pub fn parts(models: &Path, threads: i32) -> crate::Result<crate::engine::EngineParts> {
    use crate::devices::CpalCapture;
    use crate::io::RingPlayback;
    use crate::sherpa::{RecognizerKind, SherpaRecognizer, SileroVad};
    use crate::stt::Deferred;

    let missing = missing_files(models);
    if !missing.is_empty() {
        return Err(crate::error::VoiceError::Model(format!(
            "voice models are missing: {}",
            missing.join(", ")
        )));
    }
    let vad = SileroVad::load(&models.join(VAD_FILE), 0.5, 100)?;
    // Seconds of work: what is said meanwhile is recorded and recognised afterwards.
    let dir = models.join(RECOGNIZER_DIR);
    let recognizer = Deferred::new("parakeet", move || {
        let r = SherpaRecognizer::load(&dir, &RecognizerKind::Parakeet, threads)?;
        Ok(Box::new(r))
    });
    Ok(crate::engine::EngineParts {
        capture: Box::new(CpalCapture::new(None)),
        playback: std::sync::Arc::new(RingPlayback::new(22_050)?),
        vad: Box::new(vad),
        recognizer: Box::new(recognizer),
        synthesizer: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_folder_misses_everything_and_a_complete_one_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let missing = missing_files(dir.path());
        assert_eq!(missing.len(), 1 + RECOGNIZER_FILES.len());
        assert!(missing.contains(&VAD_FILE.to_owned()));
        assert!(
            missing.iter().all(|m| !m.starts_with('/')),
            "names only: {missing:?}"
        );

        std::fs::write(dir.path().join(VAD_FILE), b"x").unwrap();
        std::fs::create_dir(dir.path().join(RECOGNIZER_DIR)).unwrap();
        for f in RECOGNIZER_FILES {
            std::fs::write(dir.path().join(RECOGNIZER_DIR).join(f), b"x").unwrap();
        }
        assert!(missing_files(dir.path()).is_empty());

        std::fs::remove_file(dir.path().join(RECOGNIZER_DIR).join("joiner.int8.onnx")).unwrap();
        assert_eq!(missing_files(dir.path()).len(), 1);
    }

    #[test]
    fn a_missing_folder_is_reported_not_a_panic() {
        assert_eq!(
            missing_files(Path::new("/nonexistent/sky-models")).len(),
            1 + RECOGNIZER_FILES.len()
        );
    }
}
