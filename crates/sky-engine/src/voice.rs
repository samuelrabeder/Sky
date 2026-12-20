//! Energy-based end-of-utterance detection.
//!
//! Push-to-talk needs no endpointing; hands-free input does. This detector
//! works on 16-bit mono frames, tracks the background noise level with an
//! asymmetric moving average (falls fast, rises slowly, frozen during
//! speech) and reports speech start and end with hangover times. It costs
//! one pass over each frame, so it can run on every audio callback and decide
//! when to hand audio to the (expensive) speech recogniser.
//!
//! Limits: energy cannot tell speech from other loud sounds. A neural voice
//! activity detector is more accurate in noise; this one is the dependency-
//! free baseline and the fallback.

#[derive(Debug, Clone, PartialEq)]
pub struct EndpointConfig {
    pub sample_rate: u32,
    /// Speech must last this long before `SpeechStart` is reported.
    pub min_speech_ms: u32,
    /// Silence after speech that ends the utterance.
    pub end_silence_ms: u32,
    /// Hard cap on one utterance.
    pub max_utterance_ms: u32,
    /// Speech threshold as a multiple of the noise floor (RMS).
    pub ratio: f32,
    /// Absolute minimum RMS for speech, in 16-bit units.
    pub min_rms: f32,
}

impl Default for EndpointConfig {
    fn default() -> Self {
        Self {
            sample_rate: 16_000,
            min_speech_ms: 120,
            end_silence_ms: 400,
            max_utterance_ms: 30_000,
            ratio: 3.0,
            min_rms: 300.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndpointEvent {
    /// Speech began `lookback_ms` before the end of the current frame; keep at
    /// least that much audio buffered to avoid cutting the first syllable.
    SpeechStart { lookback_ms: u32 },
    /// The utterance ended; `speech_ms` excludes the trailing silence.
    SpeechEnd { speech_ms: u32 },
    /// The utterance hit `max_utterance_ms`.
    MaxLength { speech_ms: u32 },
}

#[derive(Debug, Clone)]
pub struct Endpointer {
    cfg: EndpointConfig,
    noise: f32,
    in_speech: bool,
    voiced_ms: u32,
    silence_ms: u32,
    utterance_ms: u32,
}

/// Root mean square of a frame.
pub fn rms(frame: &[i16]) -> f32 {
    if frame.is_empty() {
        return 0.0;
    }
    let sum: f64 = frame.iter().map(|&s| f64::from(s) * f64::from(s)).sum();
    (sum / frame.len() as f64).sqrt() as f32
}

impl Endpointer {
    pub fn new(cfg: EndpointConfig) -> Self {
        let noise = cfg.min_rms / cfg.ratio;
        Self {
            cfg,
            noise,
            in_speech: false,
            voiced_ms: 0,
            silence_ms: 0,
            utterance_ms: 0,
        }
    }

    pub fn in_speech(&self) -> bool {
        self.in_speech
    }

    pub fn noise_floor(&self) -> f32 {
        self.noise
    }

    /// Processes one frame (any length; 10 to 30 ms is typical).
    pub fn process(&mut self, frame: &[i16]) -> Option<EndpointEvent> {
        if frame.is_empty() || self.cfg.sample_rate == 0 {
            return None;
        }
        let ms = (frame.len() as u64 * 1000 / u64::from(self.cfg.sample_rate)) as u32;
        let level = rms(frame);
        let threshold = (self.noise * self.cfg.ratio).max(self.cfg.min_rms);
        let voiced = level > threshold;

        if !self.in_speech {
            if voiced {
                self.voiced_ms += ms;
                if self.voiced_ms >= self.cfg.min_speech_ms {
                    self.in_speech = true;
                    self.silence_ms = 0;
                    self.utterance_ms = self.voiced_ms;
                    return Some(EndpointEvent::SpeechStart {
                        lookback_ms: self.voiced_ms,
                    });
                }
            } else {
                self.voiced_ms = 0;
                // Fall fast, rise slowly.
                let a = if level < self.noise { 0.3 } else { 0.02 };
                self.noise = (1.0 - a) * self.noise + a * level.max(1.0);
            }
            return None;
        }

        self.utterance_ms += ms;
        if voiced {
            self.silence_ms = 0;
        } else {
            self.silence_ms += ms;
        }
        if self.silence_ms >= self.cfg.end_silence_ms {
            let speech_ms = self.utterance_ms - self.silence_ms;
            self.finish();
            return Some(EndpointEvent::SpeechEnd { speech_ms });
        }
        if self.utterance_ms >= self.cfg.max_utterance_ms {
            let speech_ms = self.utterance_ms - self.silence_ms;
            self.finish();
            return Some(EndpointEvent::MaxLength { speech_ms });
        }
        None
    }

    fn finish(&mut self) {
        self.in_speech = false;
        self.voiced_ms = 0;
        self.silence_ms = 0;
        self.utterance_ms = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: usize = 320; // 20 ms at 16 kHz

    /// Deterministic pseudo-random noise of roughly the given RMS.
    fn noise(seed: &mut u32, amp: f32) -> Vec<i16> {
        (0..FRAME)
            .map(|_| {
                *seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let u = (*seed >> 16) as f32 / 65_535.0 * 2.0 - 1.0;
                (u * amp * 1.73) as i16
            })
            .collect()
    }

    fn tone(amp: f32, phase: &mut f32) -> Vec<i16> {
        (0..FRAME)
            .map(|_| {
                *phase += 2.0 * std::f32::consts::PI * 220.0 / 16_000.0;
                (phase.sin() * amp) as i16
            })
            .collect()
    }

    fn run(frames: &[Vec<i16>]) -> Vec<(usize, EndpointEvent)> {
        let mut e = Endpointer::new(EndpointConfig::default());
        frames
            .iter()
            .enumerate()
            .filter_map(|(i, f)| e.process(f).map(|ev| (i, ev)))
            .collect()
    }

    #[test]
    fn detects_utterance_in_quiet_room() {
        let mut s = 1;
        let mut p = 0.0;
        let mut frames: Vec<Vec<i16>> = (0..25).map(|_| noise(&mut s, 50.0)).collect();
        frames.extend((0..50).map(|_| tone(4000.0, &mut p))); // 1 s speech
        frames.extend((0..30).map(|_| noise(&mut s, 50.0)));
        let ev = run(&frames);
        assert_eq!(ev.len(), 2, "{ev:?}");
        assert!(matches!(
            ev[0].1,
            EndpointEvent::SpeechStart {
                lookback_ms: 120..=140
            }
        ));
        assert_eq!(ev[0].0, 25 + 5); // 6th voiced frame (120 ms)
        match ev[1].1 {
            EndpointEvent::SpeechEnd { speech_ms } => {
                assert!((980..=1020).contains(&speech_ms), "{speech_ms}")
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(ev[1].0, 25 + 50 + 19); // 400 ms of silence
    }

    #[test]
    fn short_click_is_ignored() {
        let mut s = 7;
        let mut p = 0.0;
        let mut frames: Vec<Vec<i16>> = (0..20).map(|_| noise(&mut s, 50.0)).collect();
        frames.extend((0..3).map(|_| tone(8000.0, &mut p))); // 60 ms
        frames.extend((0..20).map(|_| noise(&mut s, 50.0)));
        assert!(run(&frames).is_empty());
    }

    #[test]
    fn adapts_to_steady_fan_noise() {
        // Loud steady noise (RMS ~800) must not count as speech once learned.
        let mut s = 3;
        let mut e = Endpointer::new(EndpointConfig::default());
        let mut events = 0;
        // ramp the noise up slowly, as when a fan spins up
        for i in 0..400 {
            let amp = 100.0 + (i as f32).min(200.0) * 3.5;
            if e.process(&noise(&mut s, amp)).is_some() {
                events += 1;
            }
        }
        assert_eq!(events, 0, "noise floor {}", e.noise_floor());
        assert!(e.noise_floor() > 400.0);
        // speech well above the fan is still detected
        let mut p = 0.0;
        let found = (0..20).any(|_| {
            matches!(
                e.process(&tone(9000.0, &mut p)),
                Some(EndpointEvent::SpeechStart { .. })
            )
        });
        assert!(found);
    }

    #[test]
    fn pauses_within_a_sentence_do_not_end_it() {
        let mut s = 5;
        let mut p = 0.0;
        let mut frames: Vec<Vec<i16>> = (0..10).map(|_| noise(&mut s, 50.0)).collect();
        frames.extend((0..20).map(|_| tone(4000.0, &mut p)));
        frames.extend((0..10).map(|_| noise(&mut s, 50.0))); // 200 ms pause
        frames.extend((0..20).map(|_| tone(4000.0, &mut p)));
        frames.extend((0..25).map(|_| noise(&mut s, 50.0)));
        let ev = run(&frames);
        assert_eq!(ev.len(), 2, "{ev:?}");
    }

    #[test]
    fn max_length_cuts_long_speech() {
        let cfg = EndpointConfig {
            max_utterance_ms: 1000,
            ..EndpointConfig::default()
        };
        let mut e = Endpointer::new(cfg);
        let mut p = 0.0;
        let ev: Vec<_> = (0..100)
            .filter_map(|_| e.process(&tone(4000.0, &mut p)))
            .collect();
        assert!(ev
            .iter()
            .any(|x| matches!(x, EndpointEvent::MaxLength { .. })));
    }

    #[test]
    fn rms_and_empty_frames() {
        assert_eq!(rms(&[]), 0.0);
        assert!((rms(&[3, -3, 3, -3]) - 3.0).abs() < 1e-6);
        let mut e = Endpointer::new(EndpointConfig::default());
        assert_eq!(e.process(&[]), None);
    }
}
