//! Speech-to-text interface and the streaming wrapper.
//!
//! Most strong open models (Whisper, Parakeet) decode a whole utterance at once. To still give
//! live feedback, [`StreamingTranscriber`] re-decodes the growing utterance every
//! `partial_interval_ms` of new audio and reports the hypothesis as a partial result. The
//! final result is a full decode of the complete utterance, except that an utterance longer than
//! `segment_ms` is worked out in pieces, cut at pauses: that bounds memory and the wait at the
//! end without losing anything. Models that are streaming by design can implement
//! [`Recognizer`] and are used the same way.

use std::thread::JoinHandle;

use crate::error::{Result, VoiceError};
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

type Load = std::sync::Arc<dyn Fn() -> Result<Box<dyn Recognizer>> + Send + Sync>;

/// A recognizer that loads in the background, so that recording can start before the model is
/// ready. The first call waits for it; the engine queues the audio meanwhile. When loading fails
/// that call reports it, and the next one tries again.
pub struct Deferred {
    name: String,
    load: Load,
    loading: Option<JoinHandle<Result<Box<dyn Recognizer>>>>,
    ready: Option<Box<dyn Recognizer>>,
}

impl Deferred {
    /// Starts loading.
    pub fn new(
        name: &str,
        load: impl Fn() -> Result<Box<dyn Recognizer>> + Send + Sync + 'static,
    ) -> Self {
        let load: Load = std::sync::Arc::new(load);
        let job = load.clone();
        Self {
            name: name.to_owned(),
            load,
            loading: Some(std::thread::spawn(move || job())),
            ready: None,
        }
    }
}

impl Recognizer for Deferred {
    fn name(&self) -> &str {
        &self.name
    }
    fn transcribe(&mut self, audio: &[f32], language: &Language) -> Result<Transcript> {
        let rec = match self.ready.take() {
            Some(rec) => rec,
            None => match self.loading.take() {
                Some(job) => job
                    .join()
                    .map_err(|_| VoiceError::Model("loading the model failed".into()))??,
                None => (self.load)()?,
            },
        };
        self.ready.insert(rec).transcribe(audio, language)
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
    /// long utterances.
    pub partial_window_ms: u64,
    /// An utterance that reaches this length is cut at the quietest place of its second half;
    /// the part before is decoded for good and its audio released.
    pub segment_ms: u64,
}

impl Default for StreamingConfig {
    fn default() -> Self {
        Self {
            partial_interval_ms: 500,
            min_partial_audio_ms: 600,
            partial_window_ms: 8_000,
            segment_ms: 30_000,
        }
    }
}

/// Wraps a [`Recognizer`] into push-style streaming.
pub struct StreamingTranscriber<R: Recognizer> {
    rec: R,
    cfg: StreamingConfig,
    /// What is not decoded for good yet.
    audio: Vec<f32>,
    /// The text of the segments before `audio`.
    settled: String,
    settled_samples: usize,
    settled_decode_ms: u64,
    since_partial: usize,
    language: Language,
    last_partial: String,
}

fn ms_to_samples(ms: u64) -> usize {
    (ms * u64::from(PIPELINE_RATE) / 1000) as usize
}

/// Length of the pause looked for when a long utterance is cut.
const CUT_WINDOW: usize = PIPELINE_RATE as usize * 3 / 10;
const CUT_STEP: usize = PIPELINE_RATE as usize / 20;

/// The middle of the quietest [`CUT_WINDOW`] in the second half of `audio`; the latest one when
/// several are equally quiet.
fn quietest_cut(audio: &[f32]) -> usize {
    let mut best = (f32::INFINITY, audio.len());
    let mut start = audio.len() / 2;
    while start + CUT_WINDOW <= audio.len() {
        let energy: f32 = audio[start..start + CUT_WINDOW].iter().map(|s| s * s).sum();
        if energy <= best.0 {
            best = (energy, start + CUT_WINDOW / 2);
        }
        start += CUT_STEP;
    }
    best.1
}

impl<R: Recognizer> StreamingTranscriber<R> {
    /// Creates a transcriber.
    pub fn new(rec: R, cfg: StreamingConfig, language: Language) -> Self {
        Self {
            rec,
            cfg,
            audio: Vec::new(),
            settled: String::new(),
            settled_samples: 0,
            settled_decode_ms: 0,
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
        self.clear();
        self.audio.extend_from_slice(preroll);
    }

    fn clear(&mut self) {
        self.audio.clear();
        self.settled.clear();
        self.settled_samples = 0;
        self.settled_decode_ms = 0;
        self.since_partial = 0;
        self.last_partial.clear();
    }

    /// Decodes full segments for good and releases their audio.
    fn settle(&mut self) -> Result<()> {
        let segment = ms_to_samples(self.cfg.segment_ms).max(2 * CUT_WINDOW);
        while self.audio.len() >= segment {
            let cut = quietest_cut(&self.audio[..segment]);
            let t = self.rec.transcribe(&self.audio[..cut], &self.language)?;
            self.settle_text(&t);
            self.audio.drain(..cut);
            self.settled_samples += cut;
        }
        Ok(())
    }

    fn settle_text(&mut self, t: &Transcript) {
        let text = t.text.trim();
        if !text.is_empty() {
            if !self.settled.is_empty() {
                self.settled.push(' ');
            }
            self.settled.push_str(text);
        }
        self.settled_decode_ms += t.decode_ms;
    }

    /// Buffered audio length in milliseconds.
    pub fn buffered_ms(&self) -> u64 {
        self.audio.len() as u64 * 1000 / u64::from(PIPELINE_RATE)
    }

    /// Adds audio. Returns a partial transcript when one is due and its text changed.
    pub fn push(&mut self, samples: &[f32]) -> Result<Option<Transcript>> {
        self.audio.extend_from_slice(samples);
        self.since_partial += samples.len();
        self.settle()?;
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
    pub fn push_without_decode(&mut self, samples: &[f32]) {
        self.audio.extend_from_slice(samples);
    }

    /// Ends the utterance and returns the final transcript of all of it.
    pub fn finish(&mut self) -> Result<Transcript> {
        self.settle()?;
        let mut t = self.rec.transcribe(&self.audio, &self.language)?;
        if self.settled_samples > 0 {
            self.settle_text(&t);
            t.text = std::mem::take(&mut self.settled);
            t.audio_ms += self.settled_samples as u64 * 1000 / u64::from(PIPELINE_RATE);
            t.decode_ms = self.settled_decode_ms;
        }
        self.clear();
        Ok(t)
    }

    /// Drops the utterance without decoding.
    pub fn abort(&mut self) {
        self.audio.iter_mut().for_each(|s| *s = 0.0);
        self.clear();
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

    /// Hears the numbers of the seconds that are not silent.
    struct Seconds;
    impl Recognizer for Seconds {
        fn name(&self) -> &str {
            "seconds"
        }
        fn transcribe(&mut self, audio: &[f32], _l: &Language) -> Result<Transcript> {
            let mut heard: Vec<String> = Vec::new();
            for s in audio.iter().filter(|s| **s != 0.0) {
                let word = format!("{:.0}", s * 1000.0);
                if heard.last() != Some(&word) {
                    heard.push(word);
                }
            }
            Ok(Transcript {
                text: heard.join(" "),
                language: None,
                audio_ms: audio.len() as u64 / 16,
                decode_ms: 1,
            })
        }
    }

    /// Second `n` (from 1) is 0.7 s of the value n/1000 and 0.3 s of silence.
    fn spoken(seconds: usize) -> Vec<f32> {
        (1..=seconds)
            .flat_map(|n| {
                let mut s = vec![n as f32 / 1000.0; 11_200];
                s.resize(16_000, 0.0);
                s
            })
            .collect()
    }

    #[test]
    fn long_speech_keeps_every_word_with_bounded_memory() {
        let expected: Vec<String> = (1..=200).map(|n| n.to_string()).collect();
        let audio = spoken(200);
        // In small pieces, and all at once right before the end.
        for piece in [1_600, audio.len()] {
            let mut t =
                StreamingTranscriber::new(Seconds, StreamingConfig::default(), Language::Auto);
            t.begin(&[]);
            for (i, p) in audio.chunks(piece).enumerate() {
                if piece == audio.len() {
                    t.push_without_decode(p);
                } else {
                    t.push(p).unwrap();
                    assert!(t.buffered_ms() <= 30_000, "piece {i}");
                }
            }
            let f = t.finish().unwrap();
            assert_eq!(f.text.split(' ').collect::<Vec<_>>(), expected);
            assert_eq!(f.audio_ms, 200_000);
            assert!(f.decode_ms > 1);
            // Nothing is left for the next utterance.
            t.begin(&[]);
            t.push(&spoken(1)).unwrap();
            assert_eq!(t.finish().unwrap().text, "1");
        }
    }

    #[test]
    fn speech_before_a_long_pause_is_kept() {
        let mut t = StreamingTranscriber::new(Seconds, StreamingConfig::default(), Language::Auto);
        t.push(&spoken(5)).unwrap();
        for _ in 0..115 {
            t.push(&vec![0.0; 16_000]).unwrap();
        }
        assert_eq!(t.finish().unwrap().text, "1 2 3 4 5");
    }

    #[test]
    fn aborting_forgets_settled_text() {
        let mut t = StreamingTranscriber::new(Seconds, StreamingConfig::default(), Language::Auto);
        t.push(&spoken(40)).unwrap();
        t.abort();
        t.push(&spoken(1)).unwrap();
        assert_eq!(t.finish().unwrap().text, "1");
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

    #[test]
    fn a_deferred_recognizer_waits_reports_a_failed_load_and_tries_again() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let loads = std::sync::Arc::new(AtomicUsize::new(0));
        let count = loads.clone();
        let mut r = Deferred::new("counting", move || {
            std::thread::sleep(std::time::Duration::from_millis(50));
            if count.fetch_add(1, Ordering::SeqCst) == 0 {
                return Err(VoiceError::Model("broken file".into()));
            }
            Ok(Box::new(Counting { calls: vec![] }))
        });
        let audio = vec![0.0; 1600];
        let e = r.transcribe(&audio, &Language::Auto).unwrap_err();
        assert!(e.to_string().contains("broken file"));
        for _ in 0..2 {
            let t = r.transcribe(&audio, &Language::Auto).unwrap();
            assert_eq!(t.text, "wort");
        }
        assert_eq!(
            loads.load(Ordering::SeqCst),
            2,
            "loaded once after the failure"
        );
    }
}
