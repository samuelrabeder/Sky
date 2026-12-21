//! Small shared types.

use serde::{Deserialize, Serialize};

/// Sample rate of the internal pipeline. All recognizers and the VAD run at 16 kHz mono.
pub const PIPELINE_RATE: u32 = 16_000;
/// Pipeline frame length: 10 ms at 16 kHz.
pub const FRAME_SAMPLES: usize = 160;
/// Duration of one pipeline frame in milliseconds.
pub const FRAME_MS: u64 = 10;

/// A spoken language the engine can be told to expect.
///
/// `GermanAustria` uses the same acoustic models as `German`; it only changes
/// the vocabulary hints and the voice-command phrase lists.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Language {
    /// Let the recognizer detect the language.
    Auto,
    /// German (Germany).
    German,
    /// German (Austria).
    GermanAustria,
    /// English.
    English,
    /// Any other BCP-47 primary subtag, e.g. `fr`.
    Other(String),
}

impl Language {
    /// Parses a BCP-47 tag such as `de`, `de-AT`, `en-US`. Unknown or empty tags become `Auto`.
    pub fn from_tag(tag: &str) -> Language {
        let t = tag.trim().replace('_', "-").to_ascii_lowercase();
        match t.as_str() {
            "" | "auto" => Language::Auto,
            "de-at" => Language::GermanAustria,
            "de" | "de-de" | "de-ch" => Language::German,
            "en" | "en-us" | "en-gb" | "en-au" | "en-ca" => Language::English,
            other => {
                let primary = other.split('-').next().unwrap_or("");
                if primary.len() == 2 && primary.chars().all(|c| c.is_ascii_lowercase()) {
                    Language::Other(primary.to_string())
                } else {
                    Language::Auto
                }
            }
        }
    }

    /// Two-letter code passed to multilingual recognizers; `None` means auto-detect.
    pub fn model_code(&self) -> Option<&str> {
        match self {
            Language::Auto => None,
            Language::German | Language::GermanAustria => Some("de"),
            Language::English => Some("en"),
            Language::Other(c) => Some(c.as_str()),
        }
    }

    /// True for German and Austrian German.
    pub fn is_german(&self) -> bool {
        matches!(self, Language::German | Language::GermanAustria)
    }
}

/// Result of recognizing one utterance (or a partial hypothesis of it).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transcript {
    /// Recognized text, trimmed.
    pub text: String,
    /// Language reported by the recognizer, if it reports one.
    pub language: Option<String>,
    /// Length of the audio that was recognized.
    pub audio_ms: u64,
    /// Wall-clock time spent decoding.
    pub decode_ms: u64,
}
