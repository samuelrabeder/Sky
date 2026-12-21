//! Voice activity detection.
//!
//! [`Vad`] is the backend-neutral interface; [`EnergyVad`] is the dependency-free default
//! and the Silero model is available through the `sherpa` feature (`sherpa::SileroVad`).

use crate::audio::{dbfs, rms};
use crate::error::Result;

/// Frame-wise speech detector for 16 kHz mono audio.
pub trait Vad: Send {
    /// Feeds one frame and returns whether speech is currently active.
    fn process(&mut self, frame: &[f32]) -> Result<bool>;
    /// Forgets all adaptive state (call when the input device changes).
    fn reset(&mut self);
}

/// Parameters of [`EnergyVad`].
#[derive(Debug, Clone)]
pub struct EnergyVadConfig {
    /// How far above the tracked noise floor a frame must be to start speech (dB).
    pub onset_margin_db: f32,
    /// Speech continues while the level stays above `floor + onset - release` (dB).
    pub release_db: f32,
    /// Level below which a frame is never speech, whatever the noise floor (dBFS).
    pub absolute_floor_dbfs: f32,
    /// Noise floor rise speed per frame (dB), so steady noise is absorbed within seconds.
    pub floor_rise_db: f32,
}

impl Default for EnergyVadConfig {
    fn default() -> Self {
        Self {
            onset_margin_db: 10.0,
            release_db: 4.0,
            absolute_floor_dbfs: -52.0,
            floor_rise_db: 0.05,
        }
    }
}

/// Adaptive energy detector with hysteresis. Robust to steady background noise because the
/// threshold follows a slowly rising minimum of the frame level. Much weaker than a neural
/// VAD on non-stationary noise; it exists as a cheap fallback and for tests.
#[derive(Debug, Clone)]
pub struct EnergyVad {
    cfg: EnergyVadConfig,
    floor_db: f32,
    active: bool,
    primed: bool,
}

impl EnergyVad {
    /// Creates a detector with the default configuration.
    pub fn new() -> Self {
        Self::with_config(EnergyVadConfig::default())
    }

    /// Creates a detector with custom parameters.
    pub fn with_config(cfg: EnergyVadConfig) -> Self {
        Self {
            floor_db: cfg.absolute_floor_dbfs,
            cfg,
            active: false,
            primed: false,
        }
    }

    /// Current noise floor estimate in dBFS.
    pub fn noise_floor_dbfs(&self) -> f32 {
        self.floor_db
    }
}

impl Default for EnergyVad {
    fn default() -> Self {
        Self::new()
    }
}

impl Vad for EnergyVad {
    fn process(&mut self, frame: &[f32]) -> Result<bool> {
        let level = dbfs(rms(frame));
        if !self.primed {
            self.floor_db = level.max(self.cfg.absolute_floor_dbfs - 10.0);
            self.primed = true;
        }
        // Floor follows downwards immediately and upwards slowly, never while speech is active.
        if level < self.floor_db {
            self.floor_db = level;
        } else if !self.active {
            self.floor_db += self.cfg.floor_rise_db;
        }
        let onset = (self.floor_db + self.cfg.onset_margin_db).max(self.cfg.absolute_floor_dbfs);
        let release = onset - self.cfg.release_db;
        self.active = if self.active {
            level > release
        } else {
            level > onset
        };
        Ok(self.active)
    }

    fn reset(&mut self) {
        self.floor_db = self.cfg.absolute_floor_dbfs;
        self.active = false;
        self.primed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(amp: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (i as f32 * 0.3).sin() + amp * 0.4 * (i as f32 * 0.77).sin())
            .collect()
    }

    fn noise(amp: f32, n: usize, mut seed: u64) -> Vec<f32> {
        (0..n)
            .map(|_| {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                ((seed >> 11) as f32 / (1u64 << 53) as f32 * 2.0 - 1.0) * amp
            })
            .collect()
    }

    fn run(v: &mut EnergyVad, samples: &[f32]) -> Vec<bool> {
        samples
            .as_chunks::<160>()
            .0
            .iter()
            .map(|f| v.process(f).unwrap())
            .collect()
    }

    #[test]
    fn silence_is_not_speech() {
        let mut v = EnergyVad::new();
        assert!(run(&mut v, &vec![0.0; 16_000]).iter().all(|b| !b));
    }

    #[test]
    fn detects_loud_burst_after_quiet_room() {
        let mut v = EnergyVad::new();
        let mut audio = noise(0.002, 16_000, 1);
        audio.extend(tone(0.2, 8_000));
        audio.extend(noise(0.002, 8_000, 2));
        let flags = run(&mut v, &audio);
        let speech_frames = flags.iter().filter(|b| **b).count();
        assert!(
            (45..=55).contains(&speech_frames),
            "{speech_frames} speech frames"
        );
        assert!(
            !flags[..90].iter().any(|b| *b),
            "false positive in quiet room"
        );
        assert!(
            !flags[flags.len() - 10..].iter().any(|b| *b),
            "stuck active after burst"
        );
    }

    #[test]
    fn steady_noise_is_absorbed_into_the_floor() {
        // Loud constant hiss from the start: after the floor has adapted it must not be speech.
        let mut v = EnergyVad::new();
        let flags = run(&mut v, &noise(0.05, 16_000 * 3, 3));
        let late = &flags[flags.len() - 100..];
        assert!(
            late.iter().all(|b| !b),
            "steady noise still detected as speech"
        );
    }

    #[test]
    fn speech_above_steady_noise_is_detected() {
        let mut v = EnergyVad::new();
        let mut audio = noise(0.02, 16_000 * 2, 4);
        let burst: Vec<f32> = tone(0.3, 8_000)
            .iter()
            .zip(noise(0.02, 8_000, 5))
            .map(|(a, b)| a + b)
            .collect();
        audio.extend(burst);
        let flags = run(&mut v, &audio);
        assert!(flags[200..250].iter().filter(|b| **b).count() > 40);
    }

    #[test]
    fn reset_clears_state() {
        let mut v = EnergyVad::new();
        run(&mut v, &tone(0.3, 1600));
        v.reset();
        assert!(!v.process(&vec![0.0; 160]).unwrap());
    }
}
