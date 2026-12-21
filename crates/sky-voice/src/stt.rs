//! Speech-to-text interface and the streaming wrapper.
//!
//! Most strong open models (Whisper, Parakeet) decode a whole utterance at once. To still give
//! live feedback, [`StreamingTranscriber`] re-decodes the growing utterance every
//! `partial_interval_ms` of new audio and reports the hypothesis as a partial result. The
//! final result is a full decode of the complete utterance. Models that are streaming by
//! design can implement [`Recognizer`] and are used the same way.

use crate::error::Result;
use crate::types::{Language, Transcript, PIPELINE_RATE};

/// A speech recognizer for 16 kHz mono `f32` audio in `[-1, 1]`.
pub trait Recognizer: Send {
    /// Short identifier, e.g. `whisper-small`.
    fn name(&self) -> &str;
    /// Recognizes one utterance. `language` may be `Auto`.
    fn transcribe(&mut self, audio: &[f32], language: &Language) -> Result<Transcript>;
}

impl Recognizer for Box<dyn Recognizer> {
    fn name(&self) -> &str {
        (**self).name()
    }
    fn transcribe(&mut self, audio: &[f32], language: &Language) -> Result<Transcript> {
        (**self).transcribe(audio, language)
    }
}

/// Phrases Whisper-style models invent for silence or noise. Compared after normalization.
const HALLUCINATIONS: &[&str] = &[
    "untertitel der amara org community",
    "untertitel im auftrag des zdf fuer funk 2017",
    "vielen dank fuers zuschauen",
    "vielen dank fuer ihre aufmerksamkeit",
    "thanks for watching",
    "thank you for watching",
    "thank you",
    "you",
    "bye",
    "subtitles by the amara org community",
];

/// Drops a transcript that is a known silence hallucination, but only when the audio really is
/// quiet (RMS below about -40 dBFS). Real speech that happens to say "thank you" is kept.
pub fn filter_hallucination(text: &str, audio_rms: f32) -> String {
    let n = crate::commands::normalize(text);
    if audio_rms < 0.01 && HALLUCINATIONS.contains(&n.as_str()) {
        String::new()
    } else {
        text.to_string()
    }
}

/// Settings for [`StreamingTranscriber`].
#[derive(Debug, Clone)]
pub struct StreamingConfig {
    /// New audio needed before the next partial decode.
    pub partial_interval_ms: u64,
    /// Utterances shorter than this get no partial (decoding would only produce noise).
    pub min_partial_audio_ms: u64,
    /// Only the last this-many milliseconds are decoded for partials, bounding the cost of
    /// long utterances. The final decode always uses the whole utterance.
    pub partial_window_ms: u64,
    /// Hard cap on buffered audio; older audio is dropped beyond it (memory bound).
    pub max_audio_ms: u64,
}

impl Default for StreamingConfig {
    fn default() -> Self {
        Self {
            partial_interval_ms: 500,
            min_partial_audio_ms: 600,
            partial_window_ms: 8_000,
            max_audio_ms: 60_000,
        }
    }
}

/// Wraps a [`Recognizer`] into push-style streaming.
pub struct StreamingTranscriber<R: Recognizer> {
    rec: R,
    cfg: StreamingConfig,
    audio: Vec<f32>,
    since_partial: usize,
    language: Language,
    last_partial: String,
}

fn ms_to_samples(ms: u64) -> usize {
    (ms * u64::from(PIPELINE_RATE) / 1000) as usize
}

impl<R: Recognizer> StreamingTranscriber<R> {
    /// Creates a transcriber.
    pub fn new(rec: R, cfg: StreamingConfig, language: Language) -> Self {
        Self {
            rec,
            cfg,
            audio: Vec::new(),
            since_partial: 0,
            language,
            last_partial: String::new(),
        }
    }

    /// Changes the expected language for the following utterances.
    pub fn set_language(&mut self, language: Language) {
        self.language = language;
    }

    /// Starts a new utterance, discarding earlier audio.
    pub fn begin(&mut self, preroll: &[f32]) {
        self.audio.clear();
        self.audio.extend_from_slice(preroll);
        self.since_partial = 0;
        self.last_partial.clear();
    }

    /// Buffered audio length in milliseconds.
    pub fn buffered_ms(&self) -> u64 {
        self.audio.len() as u64 * 1000 / u64::from(PIPELINE_RATE)
    }

    /// Adds audio. Returns a partial transcript when one is due and its text changed.
    pub fn push(&mut self, samples: &[f32]) -> Result<Option<Transcript>> {
        self.audio.extend_from_slice(samples);
        self.since_partial += samples.len();
        let cap = ms_to_samples(self.cfg.max_audio_ms);
        if self.audio.len() > cap {
            let drop = self.audio.len() - cap;
            self.audio.drain(..drop);
        }
        if self.since_partial < ms_to_samples(self.cfg.partial_interval_ms)
            || self.audio.len() < ms_to_samples(self.cfg.min_partial_audio_ms)
        {
            return Ok(None);
        }
        self.since_partial = 0;
        let window = ms_to_samples(self.cfg.partial_window_ms);
        let start = self.audio.len().saturating_sub(window);
        let t = self.rec.transcribe(&self.audio[start..], &self.language)?;
        if t.text == self.last_partial || t.text.is_empty() {
            return Ok(None);
        }
        self.last_partial = t.text.clone();
        Ok(Some(t))
    }

    /// Adds audio without decoding (used when the final decode is imminent).
    pub fn push_without_decode(&mut self, samples: &[f32]) -> Result<()> {
        self.audio.extend_from_slice(samples);
        let cap = ms_to_samples(self.cfg.max_audio_ms);
        if self.audio.len() > cap {
            let drop = self.audio.len() - cap;
            self.audio.drain(..drop);
        }
        Ok(())
    }

    /// Ends the utterance and returns the final transcript of all buffered audio.
    pub fn finish(&mut self) -> Result<Transcript> {
        let t = self.rec.transcribe(&self.audio, &self.language)?;
        self.audio.clear();
        self.since_partial = 0;
        self.last_partial.clear();
        Ok(t)
    }

    /// Drops the utterance without decoding.
    pub fn abort(&mut self) {
        self.audio.iter_mut().for_each(|s| *s = 0.0);
        self.audio.clear();
        self.since_partial = 0;
        self.last_partial.clear();
    }
}

impl<R: Recognizer> Drop for StreamingTranscriber<R> {
    fn drop(&mut self) {
        self.abort();
    }
}

#[cfg(test)]
pub(crate) mod fake {
    use super::*;

    /// Recognizer that "hears" one word per 100 ms of audio and records its calls.
    pub struct Counting {
        pub calls: Vec<usize>,
    }

    impl Recognizer for Counting {
        fn name(&self) -> &str {
            "counting"
        }
        fn transcribe(&mut self, audio: &[f32], _l: &Language) -> Result<Transcript> {
            self.calls.push(audio.len());
            let words = audio.len() / 1600;
            Ok(Transcript {
                text: vec!["wort"; words].join(" "),
                language: None,
                audio_ms: audio.len() as u64 / 16,
                decode_ms: 0,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fake::Counting;
    use super::*;

    fn tr() -> StreamingTranscriber<Counting> {
        StreamingTranscriber::new(
            Counting { calls: vec![] },
            StreamingConfig::default(),
            Language::German,
        )
    }

    #[test]
    fn hallucinations_dropped_only_for_quiet_audio() {
        assert_eq!(filter_hallucination("Thank you.", 0.001), "");
        assert_eq!(filter_hallucination("Thank you.", 0.1), "Thank you.");
        assert_eq!(
            filter_hallucination("Untertitel der Amara.org-Community", 0.001),
            ""
        );
        assert_eq!(
            filter_hallucination("Schalte das Licht ein", 0.001),
            "Schalte das Licht ein"
        );
    }

    #[test]
    fn partials_arrive_on_interval_not_before_min_audio() {
        let mut t = tr();
        t.begin(&[]);
        // 400 ms: below min and interval -> nothing
        assert!(t.push(&vec![0.0; 6400]).unwrap().is_none());
        // 700 ms total, 700 ms since start -> due
        let p = t.push(&vec![0.0; 4800]).unwrap().expect("partial");
        assert_eq!(p.text.split(' ').count(), 7);
        // only 200 ms new -> not due
        assert!(t.push(&vec![0.0; 3200]).unwrap().is_none());
    }

    #[test]
    fn unchanged_text_is_not_repeated() {
        struct Fixed;
        impl Recognizer for Fixed {
            fn name(&self) -> &str {
                "fixed"
            }
            fn transcribe(&mut self, _a: &[f32], _l: &Language) -> Result<Transcript> {
                Ok(Transcript {
                    text: "hallo".into(),
                    language: None,
                    audio_ms: 0,
                    decode_ms: 0,
                })
            }
        }
        let mut t = StreamingTranscriber::new(Fixed, StreamingConfig::default(), Language::Auto);
        assert!(t.push(&vec![0.0; 16_000]).unwrap().is_some());
        assert!(t.push(&vec![0.0; 16_000]).unwrap().is_none());
    }

    #[test]
    fn partial_window_bounds_decode_length_but_final_uses_everything() {
        let mut t = tr();
        for _ in 0..20 {
            t.push(&vec![0.0; 16_000]).unwrap();
        }
        let max_partial = t.rec.calls.iter().copied().max().unwrap();
        assert!(
            max_partial <= 8_000 * 16,
            "partial decoded {max_partial} samples"
        );
        let f = t.finish().unwrap();
        assert_eq!(f.audio_ms, 20_000);
    }

    #[test]
    fn audio_buffer_is_capped() {
        let mut t = tr();
        for _ in 0..70 {
            t.push(&vec![0.0; 16_000]).unwrap();
        }
        assert!(t.buffered_ms() <= 60_000);
    }

    #[test]
    fn preroll_is_part_of_final_and_abort_clears() {
        let mut t = tr();
        t.begin(&vec![0.0; 8_000]);
        t.push(&vec![0.0; 8_000]).unwrap();
        assert_eq!(t.finish().unwrap().audio_ms, 1000);
        t.push(&vec![0.0; 1_600]).unwrap();
        t.abort();
        assert_eq!(t.buffered_ms(), 0);
    }
}
