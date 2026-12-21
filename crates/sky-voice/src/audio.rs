//! Sample conversion, resampling, gain and level metering.
//!
//! Audio only ever lives in bounded in-memory buffers; nothing in this module writes to disk.

use crate::error::{Result, VoiceError};
use rubato::{FftFixedInOut, Resampler};

/// Converts signed 16-bit samples to `f32` in `[-1, 1)`.
pub fn i16_to_f32(input: &[i16]) -> Vec<f32> {
    input.iter().map(|&s| f32::from(s) / 32768.0).collect()
}

/// Converts `f32` samples to signed 16-bit with clamping.
pub fn f32_to_i16(input: &[f32]) -> Vec<i16> {
    input
        .iter()
        .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16)
        .collect()
}

/// Averages interleaved channels down to mono.
pub fn downmix_to_mono(interleaved: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return interleaved.to_vec();
    }
    interleaved
        .chunks_exact(channels)
        .map(|c| c.iter().sum::<f32>() / channels as f32)
        .collect()
}

/// Converts decibels to a linear factor.
pub fn db_to_linear(db: f32) -> f32 {
    10f32.powf(db / 20.0)
}

/// Multiplies samples by `gain` and clamps to `[-1, 1]` (no wrap-around, no NaN).
pub fn apply_gain(samples: &mut [f32], gain: f32) {
    let g = if gain.is_finite() { gain } else { 0.0 };
    for s in samples {
        *s = (*s * g).clamp(-1.0, 1.0);
    }
}

/// Root mean square of a block, in linear units. Empty input gives 0.
pub fn rms(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

/// Level in dBFS, floored at -100 dB.
pub fn dbfs(linear: f32) -> f32 {
    if linear <= 1e-5 {
        -100.0
    } else {
        20.0 * linear.log10()
    }
}

/// Streaming sample-rate converter for mono audio.
///
/// Input of any length is accepted; output is produced in whole resampler chunks and the
/// remainder is carried over to the next call.
pub struct StreamResampler {
    inner: Option<FftFixedInOut<f32>>,
    pending: Vec<f32>,
    chunk_in: usize,
}

impl StreamResampler {
    /// Creates a converter. `from == to` is a pass-through.
    pub fn new(from: u32, to: u32) -> Result<Self> {
        if from == 0 || to == 0 {
            return Err(VoiceError::Config("sample rate must be > 0".into()));
        }
        if from == to {
            return Ok(Self {
                inner: None,
                pending: Vec::new(),
                chunk_in: 0,
            });
        }
        // Ask for about 10 ms of input per chunk; the resampler rounds to a valid size.
        let wanted = (from as usize / 100).max(1);
        let r = FftFixedInOut::<f32>::new(from as usize, to as usize, wanted, 1)
            .map_err(|e| VoiceError::Audio(format!("resampler {from}->{to}: {e}")))?;
        let chunk_in = r.input_frames_next();
        Ok(Self {
            inner: Some(r),
            pending: Vec::new(),
            chunk_in,
        })
    }

    /// Converts a block; may return fewer samples than the rate ratio suggests (buffering).
    pub fn process(&mut self, input: &[f32]) -> Result<Vec<f32>> {
        let Some(r) = self.inner.as_mut() else {
            return Ok(input.to_vec());
        };
        self.pending.extend_from_slice(input);
        let mut out = Vec::new();
        while self.pending.len() >= self.chunk_in {
            let chunk: Vec<f32> = self.pending.drain(..self.chunk_in).collect();
            let res = r
                .process(&[chunk], None)
                .map_err(|e| VoiceError::Audio(format!("resample: {e}")))?;
            out.extend_from_slice(&res[0]);
        }
        Ok(out)
    }

    /// Drops buffered input and internal filter state (use between utterances).
    pub fn reset(&mut self) {
        self.pending.clear();
        if let Some(r) = self.inner.as_mut() {
            r.reset();
        }
    }
}

/// Converts a whole buffer in one call (zero-padded to a full chunk so no tail is lost).
pub fn resample_oneshot(input: &[f32], from: u32, to: u32) -> Result<Vec<f32>> {
    if from == to {
        return Ok(input.to_vec());
    }
    let mut r = StreamResampler::new(from, to)?;
    let mut padded = input.to_vec();
    padded.resize(padded.len() + r.chunk_in * 2, 0.0);
    let mut out = r.process(&padded)?;
    let expected = (input.len() as u64 * u64::from(to) / u64::from(from)) as usize;
    out.truncate(expected);
    Ok(out)
}

/// Bounded FIFO of the most recent samples. Used for the pre-roll that is prepended to an
/// utterance so the first syllable is not cut off. It never grows past `capacity`.
#[derive(Debug, Clone)]
pub struct PreRoll {
    buf: std::collections::VecDeque<f32>,
    capacity: usize,
}

impl PreRoll {
    /// Creates a buffer holding at most `capacity` samples.
    pub fn new(capacity: usize) -> Self {
        Self {
            buf: std::collections::VecDeque::with_capacity(capacity),
            capacity,
        }
    }

    /// Appends samples, discarding the oldest ones beyond capacity.
    pub fn push(&mut self, samples: &[f32]) {
        for &s in samples {
            if self.buf.len() == self.capacity {
                self.buf.pop_front();
            }
            self.buf.push_back(s);
        }
    }

    /// Number of stored samples.
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// True if empty.
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Takes everything out, oldest first.
    pub fn drain(&mut self) -> Vec<f32> {
        self.buf.drain(..).collect()
    }

    /// Overwrites the stored audio with zeros and empties the buffer.
    pub fn wipe(&mut self) {
        for s in self.buf.iter_mut() {
            *s = 0.0;
        }
        self.buf.clear();
    }
}

impl Drop for PreRoll {
    fn drop(&mut self) {
        self.wipe();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f32, rate: u32, secs: f32, amp: f32) -> Vec<f32> {
        (0..(rate as f32 * secs) as usize)
            .map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / rate as f32).sin())
            .collect()
    }

    #[test]
    fn i16_round_trip_is_close() {
        let src = vec![0i16, 1, -1, 12345, -32768, 32767];
        let back = f32_to_i16(&i16_to_f32(&src));
        for (a, b) in src.iter().zip(back.iter()) {
            assert!((i32::from(*a) - i32::from(*b)).abs() <= 1, "{a} vs {b}");
        }
    }

    #[test]
    fn f32_to_i16_clamps() {
        assert_eq!(f32_to_i16(&[2.0, -2.0]), vec![32767, -32767]);
    }

    #[test]
    fn downmix_averages_channels() {
        assert_eq!(downmix_to_mono(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
        assert_eq!(downmix_to_mono(&[0.1, 0.2], 1), vec![0.1, 0.2]);
    }

    #[test]
    fn gain_clamps_and_handles_nan() {
        let mut a = vec![0.5, -0.9];
        apply_gain(&mut a, 3.0);
        assert_eq!(a, vec![1.0, -1.0]);
        let mut b = vec![0.5];
        apply_gain(&mut b, f32::NAN);
        assert_eq!(b, vec![0.0]);
    }

    #[test]
    fn db_conversions() {
        assert!((db_to_linear(-6.0) - 0.501).abs() < 0.01);
        assert!((dbfs(0.5) + 6.02).abs() < 0.05);
        assert_eq!(dbfs(0.0), -100.0);
        assert_eq!(rms(&[]), 0.0);
        assert!((rms(&[1.0, -1.0]) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn resample_48k_to_16k_keeps_tone_and_length() {
        let input = sine(440.0, 48_000, 1.0, 0.5);
        let out = resample_oneshot(&input, 48_000, 16_000).unwrap();
        assert!((out.len() as i64 - 16_000).abs() <= 2, "len {}", out.len());
        // Skip filter warm-up, compare amplitude of the steady part.
        let r = rms(&out[2000..14000]);
        assert!((r - 0.5 / 2f32.sqrt()).abs() < 0.02, "rms {r}");
    }

    #[test]
    fn resample_44k1_to_16k_length() {
        let input = sine(1000.0, 44_100, 0.5, 0.3);
        let out = resample_oneshot(&input, 44_100, 16_000).unwrap();
        assert!((out.len() as i64 - 8_000).abs() <= 2, "len {}", out.len());
    }

    #[test]
    fn stream_resampler_accepts_odd_block_sizes() {
        let mut r = StreamResampler::new(48_000, 16_000).unwrap();
        let input = sine(300.0, 48_000, 1.0, 0.4);
        let mut total = 0;
        for block in input.chunks(333) {
            total += r.process(block).unwrap().len();
        }
        assert!((15_000..=16_000).contains(&total), "total {total}");
    }

    #[test]
    fn passthrough_when_rates_equal() {
        let mut r = StreamResampler::new(16_000, 16_000).unwrap();
        assert_eq!(r.process(&[0.1, 0.2]).unwrap(), vec![0.1, 0.2]);
        assert!(StreamResampler::new(0, 16_000).is_err());
    }

    #[test]
    fn preroll_is_bounded_and_wipes() {
        let mut p = PreRoll::new(4);
        p.push(&[1.0, 2.0, 3.0]);
        p.push(&[4.0, 5.0, 6.0]);
        assert_eq!(p.len(), 4);
        assert_eq!(p.drain(), vec![3.0, 4.0, 5.0, 6.0]);
        assert!(p.is_empty());
        p.push(&[1.0]);
        p.wipe();
        assert!(p.is_empty());
    }
}
