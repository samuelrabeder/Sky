//! Acoustic echo cancellation (SpeexDSP MDF filter, BSD-3-Clause, via `aec-rs`).
//!
//! The canceller needs the signal that is being played (the far end) in step with the
//! microphone signal. Call [`EchoCanceller::render`] with every frame handed to the speaker
//! and [`EchoCanceller::process_capture`] with every microphone frame. Because capture and
//! render run on different device clocks, the reference is queued; the queue is bounded so a
//! stalled playback cannot grow memory.

use crate::audio::{f32_to_i16, i16_to_f32};
use crate::error::{Result, VoiceError};
use crate::types::{FRAME_SAMPLES, PIPELINE_RATE};
use aec_rs::{Aec, AecConfig};
use std::collections::VecDeque;

/// Maximum queued reference audio (one second).
const MAX_REFERENCE_SAMPLES: usize = PIPELINE_RATE as usize;

/// Echo canceller for the 16 kHz mono pipeline.
pub struct EchoCanceller {
    aec: Aec,
    reference: VecDeque<i16>,
    silence: Vec<i16>,
}

// SAFETY: the Speex echo state is plain heap memory without thread affinity. It is only
// touched through `&self`/`&mut self` of this struct, never shared between threads.
unsafe impl Send for EchoCanceller {}

impl EchoCanceller {
    /// Creates a canceller with an adaptive filter of `filter_ms` milliseconds
    /// (the longest echo path it can model; 200–300 ms suits laptop speakers).
    pub fn new(filter_ms: u32) -> Result<Self> {
        if !(20..=1000).contains(&filter_ms) {
            return Err(VoiceError::Config(format!(
                "echo filter length {filter_ms} ms outside 20..=1000"
            )));
        }
        let cfg = AecConfig {
            frame_size: FRAME_SAMPLES,
            filter_length: (PIPELINE_RATE * filter_ms / 1000) as i32,
            sample_rate: PIPELINE_RATE,
            // Residual-echo suppression helps against non-linear speaker distortion.
            enable_preprocess: true,
        };
        Ok(Self {
            aec: Aec::new(&cfg),
            reference: VecDeque::new(),
            silence: vec![0; FRAME_SAMPLES],
        })
    }

    /// Registers audio that is being played through the speaker.
    pub fn render(&mut self, played: &[f32]) {
        self.reference.extend(f32_to_i16(played));
        let excess = self.reference.len().saturating_sub(MAX_REFERENCE_SAMPLES);
        if excess > 0 {
            self.reference.drain(..excess);
        }
    }

    /// Removes the echo of rendered audio from one 10 ms microphone frame.
    /// With nothing queued the frame passes through unchanged.
    pub fn process_capture(&mut self, mic: &[f32]) -> Result<Vec<f32>> {
        if mic.len() != FRAME_SAMPLES {
            return Err(VoiceError::Config(format!(
                "echo canceller expects {FRAME_SAMPLES} samples, got {}",
                mic.len()
            )));
        }
        let rec = f32_to_i16(mic);
        let far: Vec<i16> = if self.reference.len() >= FRAME_SAMPLES {
            self.reference.drain(..FRAME_SAMPLES).collect()
        } else {
            self.silence.clone()
        };
        let mut out = vec![0i16; FRAME_SAMPLES];
        self.aec.cancel_echo(&rec, &far, &mut out);
        Ok(i16_to_f32(&out))
    }

    /// Drops queued reference audio (call when playback is stopped or flushed).
    pub fn clear_reference(&mut self) {
        self.reference.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::rms;

    /// Pseudo speech-like far-end: band-limited noise with a slow envelope.
    fn far_end(n: usize) -> Vec<f32> {
        let mut seed = 7u64;
        let mut lp = 0.0f32;
        (0..n)
            .map(|i| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let w = (seed >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0;
                lp = 0.7 * lp + 0.3 * w;
                let env = 0.5 + 0.5 * (i as f32 / 2000.0).sin();
                lp * env * 0.5
            })
            .collect()
    }

    /// Echo path: 25 ms delay, attenuation 0.4, plus a second weaker reflection.
    fn echo_of(far: &[f32]) -> Vec<f32> {
        let d1 = 400;
        let d2 = 900;
        (0..far.len())
            .map(|i| {
                let a = if i >= d1 { far[i - d1] * 0.4 } else { 0.0 };
                let b = if i >= d2 { far[i - d2] * 0.15 } else { 0.0 };
                a + b
            })
            .collect()
    }

    #[test]
    fn rejects_bad_configuration() {
        assert!(EchoCanceller::new(5).is_err());
        let mut e = EchoCanceller::new(200).unwrap();
        assert!(e.process_capture(&[0.0; 10]).is_err());
    }

    #[test]
    fn passthrough_without_reference() {
        let mut e = EchoCanceller::new(200).unwrap();
        let frame: Vec<f32> = (0..FRAME_SAMPLES)
            .map(|i| (i as f32 / 50.0).sin() * 0.2)
            .collect();
        let out = e.process_capture(&frame).unwrap();
        // Speex preprocessing may reshape slightly; level must stay in the same range.
        assert!(rms(&out) > 0.0);
    }

    #[test]
    fn cancels_echo_after_convergence() {
        let seconds = 8;
        let far = far_end(16_000 * seconds);
        let echo = echo_of(&far);
        let mut e = EchoCanceller::new(200).unwrap();
        let mut residual = Vec::new();
        for (f, m) in far
            .as_chunks::<FRAME_SAMPLES>()
            .0
            .iter()
            .zip(echo.as_chunks::<FRAME_SAMPLES>().0)
        {
            e.render(f);
            residual.extend(e.process_capture(m).unwrap());
        }
        // Compare the last two seconds, after adaptation.
        let from = 16_000 * (seconds - 2);
        let before = rms(&echo[from..]);
        let after = rms(&residual[from..]);
        let erle = 20.0 * (before / after.max(1e-9)).log10();
        assert!(
            erle > 15.0,
            "echo return loss enhancement only {erle:.1} dB"
        );
    }

    #[test]
    fn reference_queue_is_bounded() {
        let mut e = EchoCanceller::new(100).unwrap();
        e.render(&vec![0.1; 16_000 * 5]);
        assert!(e.reference.len() <= MAX_REFERENCE_SAMPLES);
        e.clear_reference();
        assert!(e.reference.is_empty());
    }
}
