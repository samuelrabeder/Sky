//! Background-noise suppression (RNNoise via `nnnoiseless`, BSD-3-Clause, pure Rust).

use crate::error::{Result, VoiceError};
use crate::types::FRAME_SAMPLES;
use nnnoiseless::DenoiseState;
use rubato::{FftFixedInOut, Resampler};

const RNN_FRAME: usize = nnnoiseless::FRAME_SIZE; // 480 samples = 10 ms at 48 kHz

/// Noise suppressor working on the 16 kHz pipeline.
///
/// RNNoise needs 48 kHz, so each 10 ms frame is upsampled, denoised and downsampled again.
/// The processing delay is a few milliseconds of resampler group delay.
pub struct Denoiser {
    state: Box<DenoiseState<'static>>,
    up: FftFixedInOut<f32>,
    down: FftFixedInOut<f32>,
    /// RNNoise suppresses its first frame (fade-in artefact); skip it.
    first: bool,
    last_speech_prob: f32,
}

impl Denoiser {
    /// Creates a denoiser. Fails only if the resamplers cannot be built.
    pub fn new() -> Result<Self> {
        let up = FftFixedInOut::<f32>::new(16_000, 48_000, FRAME_SAMPLES, 1)
            .map_err(|e| VoiceError::Audio(format!("denoise upsampler: {e}")))?;
        let down = FftFixedInOut::<f32>::new(48_000, 16_000, RNN_FRAME, 1)
            .map_err(|e| VoiceError::Audio(format!("denoise downsampler: {e}")))?;
        if up.input_frames_next() != FRAME_SAMPLES || down.input_frames_next() != RNN_FRAME {
            return Err(VoiceError::Audio("unexpected resampler chunk size".into()));
        }
        Ok(Self {
            state: DenoiseState::new(),
            up,
            down,
            first: true,
            last_speech_prob: 0.0,
        })
    }

    /// Processes exactly one 10 ms frame (160 samples at 16 kHz) and returns 160 samples.
    pub fn process_frame(&mut self, frame: &[f32]) -> Result<Vec<f32>> {
        if frame.len() != FRAME_SAMPLES {
            return Err(VoiceError::Config(format!(
                "denoiser expects {FRAME_SAMPLES} samples, got {}",
                frame.len()
            )));
        }
        let up = self
            .up
            .process(&[frame.to_vec()], None)
            .map_err(|e| VoiceError::Audio(format!("denoise up: {e}")))?;
        // nnnoiseless works on f32 values scaled like 16-bit integers.
        let scaled: Vec<f32> = up[0].iter().map(|s| s * 32768.0).collect();
        let mut out = vec![0.0f32; RNN_FRAME];
        self.last_speech_prob = self.state.process_frame(&mut out, &scaled);
        let back: Vec<f32> = out.iter().map(|s| s / 32768.0).collect();
        let down = self
            .down
            .process(&[back], None)
            .map_err(|e| VoiceError::Audio(format!("denoise down: {e}")))?;
        let mut res = down.into_iter().next().unwrap_or_default();
        if self.first {
            self.first = false;
            res.iter_mut().for_each(|s| *s = 0.0);
        }
        Ok(res)
    }

    /// RNNoise's own speech probability for the last frame (a free by-product usable as a VAD hint).
    pub fn last_speech_probability(&self) -> f32 {
        self.last_speech_prob
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::rms;

    /// Deterministic white noise (xorshift), no `rand` dependency.
    fn noise(n: usize, amp: f32, mut seed: u64) -> Vec<f32> {
        (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                ((seed >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }

    #[test]
    fn rejects_wrong_frame_size() {
        let mut d = Denoiser::new().unwrap();
        assert!(d.process_frame(&[0.0; 100]).is_err());
    }

    #[test]
    fn stationary_noise_is_strongly_attenuated() {
        let mut d = Denoiser::new().unwrap();
        let input = noise(16_000 * 2, 0.1, 42);
        let mut out = Vec::new();
        for f in input.as_chunks::<FRAME_SAMPLES>().0 {
            out.extend(d.process_frame(f).unwrap());
        }
        let tail_in = rms(&input[16_000..]);
        let tail_out = rms(&out[16_000..]);
        let atten_db = 20.0 * (tail_in / tail_out.max(1e-9)).log10();
        assert!(atten_db > 10.0, "attenuation only {atten_db:.1} dB");
    }

    #[test]
    fn output_length_matches_input() {
        let mut d = Denoiser::new().unwrap();
        let out = d.process_frame(&[0.0; FRAME_SAMPLES]).unwrap();
        assert_eq!(out.len(), FRAME_SAMPLES);
    }
}
