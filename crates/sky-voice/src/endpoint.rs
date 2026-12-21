//! Utterance segmentation: when does the user start and stop talking?
//!
//! [`Endpointer`] turns frame-wise speech flags into start/end events with a configurable
//! pause length. [`required_silence_ms`] adapts that pause to what has been said so far, so a
//! thinking pause after "and" or "und" does not end the turn while a finished question does.

use crate::types::Language;

/// Tuning of the utterance segmentation.
#[derive(Debug, Clone)]
pub struct EndpointConfig {
    /// Speech needed (continuous, tolerating tiny gaps) before an utterance starts.
    pub min_speech_ms: u64,
    /// Default pause that ends an utterance.
    pub end_silence_ms: u64,
    /// Hard limit; the utterance is cut here to bound memory and latency.
    pub max_utterance_ms: u64,
    /// Pause after a partial transcript that ends a sentence, in percent of `end_silence_ms`.
    /// Recognizers that punctuate partial results add full stops at natural pauses in the
    /// middle of a sentence, so values below 100 cut speakers off (see docs/VOICE.md).
    pub terminal_pause_pct: u64,
    /// Pause after a comma, filler or conjunction, in percent of `end_silence_ms`.
    pub continuation_pause_pct: u64,
    /// Upper bound for any adapted pause.
    pub max_end_silence_ms: u64,
    /// Re-evaluate the pause with every new partial while the pause is running (the partial
    /// that was current when the pause began describes audio from before it).
    pub reevaluate_during_pause: bool,
}

impl Default for EndpointConfig {
    fn default() -> Self {
        Self {
            min_speech_ms: 120,
            end_silence_ms: 600,
            max_utterance_ms: 30_000,
            terminal_pause_pct: 100,
            continuation_pause_pct: 160,
            max_end_silence_ms: 1500,
            reevaluate_during_pause: true,
        }
    }
}

/// Why an utterance ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndReason {
    /// A long enough pause followed the speech.
    Pause,
    /// The maximum utterance length was reached.
    MaxLength,
}

/// Event produced by [`Endpointer::feed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointEvent {
    /// Speech started; `lookback_ms` is how far before this frame the speech actually began
    /// (the audio that was needed to confirm it). Include that much pre-roll.
    Started { lookback_ms: u64 },
    /// The utterance is complete. `speech_ms` is the total voiced duration.
    Ended { reason: EndReason, speech_ms: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Idle {
        candidate_ms: u64,
        gap_ms: u64,
    },
    Speaking {
        total_ms: u64,
        voiced_ms: u64,
        silence_ms: u64,
    },
}

/// Frame-driven utterance segmenter.
#[derive(Debug, Clone)]
pub struct Endpointer {
    cfg: EndpointConfig,
    end_silence_ms: u64,
    state: State,
}

impl Endpointer {
    /// Creates a segmenter.
    pub fn new(cfg: EndpointConfig) -> Self {
        let end = cfg.end_silence_ms;
        Self {
            cfg,
            end_silence_ms: end,
            state: State::Idle {
                candidate_ms: 0,
                gap_ms: 0,
            },
        }
    }

    /// Overrides the pause length for the current utterance (see [`required_silence_ms`]).
    pub fn set_end_silence_ms(&mut self, ms: u64) {
        self.end_silence_ms = ms.max(100);
    }

    /// True while an utterance is in progress.
    pub fn in_speech(&self) -> bool {
        matches!(self.state, State::Speaking { .. })
    }

    /// Silence since the last voiced frame, 0 when idle.
    pub fn trailing_silence_ms(&self) -> u64 {
        match self.state {
            State::Speaking { silence_ms, .. } => silence_ms,
            State::Idle { .. } => 0,
        }
    }

    /// Feeds one frame of `frame_ms` milliseconds.
    pub fn feed(&mut self, is_speech: bool, frame_ms: u64) -> Option<EndpointEvent> {
        match self.state {
            State::Idle {
                candidate_ms,
                gap_ms,
            } => {
                if is_speech {
                    let c = candidate_ms + gap_ms + frame_ms;
                    if c >= self.cfg.min_speech_ms {
                        self.state = State::Speaking {
                            total_ms: c,
                            voiced_ms: c,
                            silence_ms: 0,
                        };
                        return Some(EndpointEvent::Started { lookback_ms: c });
                    }
                    self.state = State::Idle {
                        candidate_ms: c,
                        gap_ms: 0,
                    };
                } else if candidate_ms > 0 {
                    // Tolerate a short dropout inside a candidate (plosives), else forget it.
                    let g = gap_ms + frame_ms;
                    self.state = if g > 60 {
                        State::Idle {
                            candidate_ms: 0,
                            gap_ms: 0,
                        }
                    } else {
                        State::Idle {
                            candidate_ms,
                            gap_ms: g,
                        }
                    };
                }
                None
            }
            State::Speaking {
                total_ms,
                voiced_ms,
                silence_ms,
            } => {
                let total = total_ms + frame_ms;
                let (voiced, silence) = if is_speech {
                    (voiced_ms + frame_ms, 0)
                } else {
                    (voiced_ms, silence_ms + frame_ms)
                };
                if silence >= self.end_silence_ms {
                    self.finish();
                    return Some(EndpointEvent::Ended {
                        reason: EndReason::Pause,
                        speech_ms: voiced,
                    });
                }
                if total >= self.cfg.max_utterance_ms {
                    self.finish();
                    return Some(EndpointEvent::Ended {
                        reason: EndReason::MaxLength,
                        speech_ms: voiced,
                    });
                }
                self.state = State::Speaking {
                    total_ms: total,
                    voiced_ms: voiced,
                    silence_ms: silence,
                };
                None
            }
        }
    }

    /// Ends any utterance in progress without an event (e.g. push-to-talk released).
    pub fn reset(&mut self) {
        self.finish();
    }

    fn finish(&mut self) {
        self.end_silence_ms = self.cfg.end_silence_ms;
        self.state = State::Idle {
            candidate_ms: 0,
            gap_ms: 0,
        };
    }
}

// Words after which a speaker almost never stops. Words that can end a complete command
// ("Schalte das Licht ein", "Licht an bitte", "I think so") are deliberately absent.
const CONTINUATION_DE: &[&str] = &[
    "und", "oder", "aber", "weil", "dass", "denn", "wenn", "also", "sondern", "ob", "mit", "von",
    "zu", "für", "auf", "in", "der", "eine", "äh", "ähm", "hm", "ich",
];
const CONTINUATION_EN: &[&str] = &[
    "and", "or", "but", "because", "if", "the", "a", "an", "to", "of", "for", "with", "in", "on",
    "um", "uh", "er", "i",
];

/// Pause that should end the turn given the partial transcript so far.
///
/// * finished sentence (`.`, `?`, `!`): `terminal_pause_pct` of the base pause (at least 350 ms
///   when that is a shortening)
/// * trailing comma, filler or conjunction: `continuation_pause_pct` (at most
///   `max_end_silence_ms`)
/// * anything else, or no text yet: the base pause
pub fn required_silence_ms(partial: &str, language: &Language, cfg: &EndpointConfig) -> u64 {
    let base_ms = cfg.end_silence_ms;
    let text = partial.trim();
    if text.is_empty() {
        return base_ms;
    }
    let last_char = text.chars().last().unwrap_or(' ');
    if matches!(last_char, '.' | '?' | '!' | '…') && !text.ends_with("...") {
        let t = base_ms * cfg.terminal_pause_pct / 100;
        return if cfg.terminal_pause_pct < 100 {
            t.max(350.min(base_ms))
        } else {
            t.min(cfg.max_end_silence_ms)
        };
    }
    let long =
        (base_ms * cfg.continuation_pause_pct / 100).min(cfg.max_end_silence_ms.max(base_ms));
    if matches!(last_char, ',' | ';' | ':' | '-' | '–') || text.ends_with("...") {
        return long;
    }
    let last_word: String = text
        .split_whitespace()
        .next_back()
        .unwrap_or("")
        .trim_matches(|c: char| !c.is_alphanumeric())
        .to_lowercase();
    let lists: Vec<&[&str]> = match language {
        Language::German | Language::GermanAustria => vec![CONTINUATION_DE],
        Language::English => vec![CONTINUATION_EN],
        _ => vec![CONTINUATION_DE, CONTINUATION_EN],
    };
    if lists.iter().any(|l| l.contains(&last_word.as_str())) {
        return long;
    }
    base_ms
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed_many(e: &mut Endpointer, speech: bool, ms: u64) -> Vec<EndpointEvent> {
        (0..ms / 10).filter_map(|_| e.feed(speech, 10)).collect()
    }

    #[test]
    fn short_blip_is_ignored() {
        let mut e = Endpointer::new(EndpointConfig::default());
        assert!(feed_many(&mut e, true, 80).is_empty());
        assert!(feed_many(&mut e, false, 500).is_empty());
        assert!(!e.in_speech());
    }

    #[test]
    fn speech_then_pause_ends_utterance() {
        let mut e = Endpointer::new(EndpointConfig::default());
        let ev = feed_many(&mut e, true, 1000);
        assert_eq!(ev, vec![EndpointEvent::Started { lookback_ms: 120 }]);
        let ev = feed_many(&mut e, false, 700);
        assert_eq!(
            ev,
            vec![EndpointEvent::Ended {
                reason: EndReason::Pause,
                speech_ms: 1000
            }]
        );
        assert!(!e.in_speech());
    }

    #[test]
    fn short_pause_inside_speech_does_not_end_it() {
        let mut e = Endpointer::new(EndpointConfig::default());
        feed_many(&mut e, true, 500);
        assert!(feed_many(&mut e, false, 400).is_empty());
        assert!(feed_many(&mut e, true, 300).is_empty());
        assert_eq!(e.trailing_silence_ms(), 0);
        assert!(e.in_speech());
    }

    #[test]
    fn tiny_dropout_while_confirming_start_is_tolerated() {
        let mut e = Endpointer::new(EndpointConfig::default());
        feed_many(&mut e, true, 50);
        feed_many(&mut e, false, 30);
        let ev = feed_many(&mut e, true, 100);
        assert!(matches!(ev[0], EndpointEvent::Started { .. }), "{ev:?}");
    }

    #[test]
    fn max_length_cuts_long_monologue() {
        let mut e = Endpointer::new(EndpointConfig {
            max_utterance_ms: 2000,
            ..EndpointConfig::default()
        });
        let ev = feed_many(&mut e, true, 3000);
        assert!(ev.iter().any(|x| matches!(
            x,
            EndpointEvent::Ended {
                reason: EndReason::MaxLength,
                ..
            }
        )));
    }

    #[test]
    fn custom_pause_applies_and_resets_after_utterance() {
        let mut e = Endpointer::new(EndpointConfig::default());
        feed_many(&mut e, true, 400);
        e.set_end_silence_ms(1200);
        assert!(feed_many(&mut e, false, 1000).is_empty());
        assert_eq!(feed_many(&mut e, false, 300).len(), 1);
        // Next utterance uses the default again.
        feed_many(&mut e, true, 400);
        assert_eq!(feed_many(&mut e, false, 600).len(), 1);
    }

    #[test]
    fn turn_detection_uses_text() {
        let de = Language::German;
        let cfg = |base, terminal| EndpointConfig {
            end_silence_ms: base,
            terminal_pause_pct: terminal,
            ..EndpointConfig::default()
        };
        assert_eq!(required_silence_ms("", &de, &cfg(600, 100)), 600);
        // A full stop does not shorten the pause by default ...
        assert_eq!(
            required_silence_ms("Wie spät ist es?", &de, &cfg(600, 100)),
            600
        );
        // ... unless configured to.
        assert_eq!(
            required_silence_ms("Wie spät ist es?", &de, &cfg(600, 70)),
            420
        );
        assert_eq!(
            required_silence_ms("Ich möchte gern und", &de, &cfg(600, 100)),
            960
        );
        assert_eq!(required_silence_ms("Also, ähm", &de, &cfg(600, 100)), 960);
        assert_eq!(
            required_silence_ms("Schalte das Licht ein", &de, &cfg(600, 100)),
            600
        );
        assert_eq!(
            required_silence_ms("Hello there,", &Language::English, &cfg(600, 100)),
            960
        );
        assert_eq!(
            required_silence_ms("Well...", &Language::English, &cfg(600, 100)),
            960
        );
        assert_eq!(
            required_silence_ms("Go on and", &Language::English, &cfg(2000, 100)),
            2000
        );
        assert_eq!(
            required_silence_ms("Go on and", &Language::English, &cfg(1200, 100)),
            1500
        );
    }

    #[test]
    fn auto_language_uses_both_lists() {
        let cfg = EndpointConfig::default();
        assert_eq!(
            required_silence_ms("I think and", &Language::Auto, &cfg),
            960
        );
        assert_eq!(
            required_silence_ms("ich denke und", &Language::Auto, &cfg),
            960
        );
    }
}
