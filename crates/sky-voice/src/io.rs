//! Audio input and output abstractions, plus virtual devices for tests and benchmarks.
//!
//! Real devices live in [`crate::devices`] (feature `audio-io`). Everything here is plain Rust
//! and runs without hardware.

use crate::audio::{apply_gain, db_to_linear, downmix_to_mono, StreamResampler};
use crate::error::{Result, VoiceError};
use crate::types::{FRAME_SAMPLES, PIPELINE_RATE};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// What a capture read produced.
#[derive(Debug, Clone, PartialEq)]
pub enum CaptureEvent {
    /// One 10 ms frame, 160 samples, 16 kHz mono.
    Frame(Vec<f32>),
    /// Nothing arrived within the timeout.
    Timeout,
    /// The source ended (file finished) or the device disappeared.
    Ended,
}

/// A microphone-like source delivering pipeline frames.
pub trait CaptureSource: Send {
    /// Opens the device / starts the stream. Idempotent.
    fn start(&mut self) -> Result<()>;
    /// Closes the stream so the operating system's microphone indicator turns off.
    fn stop(&mut self);
    /// Blocks up to `timeout` for the next frame.
    fn next_frame(&mut self, timeout: Duration) -> Result<CaptureEvent>;
}

/// Converts interleaved device samples of any rate and channel count to 10 ms mono pipeline frames.
pub struct FrameAssembler {
    channels: usize,
    resampler: StreamResampler,
    pending: Vec<f32>,
}

impl FrameAssembler {
    /// Creates an assembler for a device format.
    pub fn new(device_rate: u32, channels: usize) -> Result<Self> {
        Ok(Self {
            channels: channels.max(1),
            resampler: StreamResampler::new(device_rate, PIPELINE_RATE)?,
            pending: Vec::new(),
        })
    }

    /// Adds interleaved samples and returns all complete frames.
    pub fn push(&mut self, interleaved: &[f32]) -> Result<Vec<Vec<f32>>> {
        let mono = downmix_to_mono(interleaved, self.channels);
        let at_16k = self.resampler.process(&mono)?;
        self.pending.extend(at_16k);
        let mut frames = Vec::new();
        while self.pending.len() >= FRAME_SAMPLES {
            frames.push(self.pending.drain(..FRAME_SAMPLES).collect());
        }
        Ok(frames)
    }
}

/// Capture source that plays back samples from memory (a decoded test recording).
/// Delivery is paced to real time when `realtime` is set, otherwise as fast as it is read.
pub struct BufferSource {
    frames: VecDeque<Vec<f32>>,
    realtime: bool,
    next_due: Option<std::time::Instant>,
    running: bool,
}

impl BufferSource {
    /// `samples` must be 16 kHz mono; a partial last frame is zero-padded.
    pub fn new(samples: &[f32], realtime: bool) -> Self {
        let frames = samples
            .chunks(FRAME_SAMPLES)
            .map(|c| {
                let mut f = c.to_vec();
                f.resize(FRAME_SAMPLES, 0.0);
                f
            })
            .collect();
        Self {
            frames,
            realtime,
            next_due: None,
            running: false,
        }
    }

    /// Appends more audio (e.g. silence after an utterance).
    pub fn append(&mut self, samples: &[f32]) {
        for c in samples.chunks(FRAME_SAMPLES) {
            let mut f = c.to_vec();
            f.resize(FRAME_SAMPLES, 0.0);
            self.frames.push_back(f);
        }
    }

    /// Frames not yet delivered.
    pub fn remaining_frames(&self) -> usize {
        self.frames.len()
    }
}

impl CaptureSource for BufferSource {
    fn start(&mut self) -> Result<()> {
        self.running = true;
        self.next_due = None;
        Ok(())
    }

    fn stop(&mut self) {
        self.running = false;
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<CaptureEvent> {
        if !self.running {
            std::thread::sleep(timeout.min(Duration::from_millis(10)));
            return Ok(CaptureEvent::Timeout);
        }
        if self.realtime {
            let now = std::time::Instant::now();
            let due = *self.next_due.get_or_insert(now);
            if due > now {
                std::thread::sleep(due - now);
            }
            self.next_due = Some(due.max(now) + Duration::from_millis(10));
        }
        match self.frames.pop_front() {
            Some(f) => Ok(CaptureEvent::Frame(f)),
            None => Ok(CaptureEvent::Ended),
        }
    }
}

/// Counters describing what a playback sink did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlaybackStats {
    /// Samples handed to the device since creation (at device rate).
    pub played_samples: u64,
    /// Samples waiting in the queue (at device rate).
    pub queued_samples: u64,
}

/// Speaker output with immediate flush.
pub trait PlaybackSink: Send + Sync {
    /// Device sample rate.
    fn sample_rate(&self) -> u32;
    /// Queues mono audio recorded at `rate` Hz.
    fn enqueue(&self, samples: &[f32], rate: u32) -> Result<()>;
    /// Discards everything queued. Returns within one device buffer period.
    fn flush(&self);
    /// Counters for latency measurement and drain detection.
    fn stats(&self) -> PlaybackStats;
    /// Sets the output gain in dB (clamped to -40..=+6).
    fn set_volume_db(&self, db: f32);
    /// Current output gain in dB.
    fn volume_db(&self) -> f32;
}

/// Thread-safe sample queue shared between producers (TTS) and the device callback.
/// Also keeps a 16 kHz copy of what was played, as the echo canceller's reference signal.
pub struct RingPlayback {
    rate: u32,
    queue: Mutex<VecDeque<f32>>,
    volume_bits: AtomicU32,
    played: AtomicU64,
    resamplers: Mutex<std::collections::HashMap<u32, StreamResampler>>,
    reference: Mutex<(StreamResampler, VecDeque<f32>)>,
    max_queue_samples: usize,
}

impl RingPlayback {
    /// Creates a queue for a device running at `rate` Hz. At most 60 s of audio is queued.
    pub fn new(rate: u32) -> Result<Self> {
        Ok(Self {
            rate,
            queue: Mutex::new(VecDeque::new()),
            volume_bits: AtomicU32::new(0f32.to_bits()),
            played: AtomicU64::new(0),
            resamplers: Mutex::new(std::collections::HashMap::new()),
            reference: Mutex::new((StreamResampler::new(rate, PIPELINE_RATE)?, VecDeque::new())),
            max_queue_samples: rate as usize * 60,
        })
    }

    /// Fills a device buffer. Missing audio becomes silence. Call from the audio callback.
    pub fn pull(&self, out: &mut [f32]) {
        let gain = db_to_linear(f32::from_bits(self.volume_bits.load(Ordering::Relaxed)));
        let n;
        {
            let mut q = lock(&self.queue);
            n = out.len().min(q.len());
            for (o, s) in out.iter_mut().zip(q.drain(..n)) {
                *o = s;
            }
        }
        out[n..].iter_mut().for_each(|s| *s = 0.0);
        apply_gain(&mut out[..n], gain);
        if n > 0 {
            self.played.fetch_add(n as u64, Ordering::Relaxed);
        }
        // Reference for echo cancellation: what the speaker actually emitted, including silence.
        let mut r = lock(&self.reference);
        if let Ok(res) = r.0.process(out) {
            r.1.extend(res);
            let excess = r.1.len().saturating_sub(PIPELINE_RATE as usize * 2);
            if excess > 0 {
                r.1.drain(..excess);
            }
        }
    }

    /// Takes the 16 kHz reference audio accumulated since the last call.
    pub fn take_reference(&self) -> Vec<f32> {
        lock(&self.reference).1.drain(..).collect()
    }
}

impl PlaybackSink for RingPlayback {
    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn enqueue(&self, samples: &[f32], rate: u32) -> Result<()> {
        let converted;
        let data: &[f32] = if rate == self.rate {
            samples
        } else {
            let mut map = lock(&self.resamplers);
            if let std::collections::hash_map::Entry::Vacant(v) = map.entry(rate) {
                v.insert(StreamResampler::new(rate, self.rate)?);
            }
            converted = map
                .get_mut(&rate)
                .ok_or_else(|| VoiceError::Audio("resampler missing".into()))?
                .process(samples)?;
            &converted
        };
        let mut q = lock(&self.queue);
        if q.len() + data.len() > self.max_queue_samples {
            return Err(VoiceError::Audio("playback queue full".into()));
        }
        q.extend(data.iter().copied());
        Ok(())
    }

    fn flush(&self) {
        lock(&self.queue).clear();
        for r in lock(&self.resamplers).values_mut() {
            r.reset();
        }
    }

    fn stats(&self) -> PlaybackStats {
        PlaybackStats {
            played_samples: self.played.load(Ordering::Relaxed),
            queued_samples: lock(&self.queue).len() as u64,
        }
    }

    fn set_volume_db(&self, db: f32) {
        let db = if db.is_finite() {
            db.clamp(-40.0, 6.0)
        } else {
            0.0
        };
        self.volume_bits.store(db.to_bits(), Ordering::Relaxed);
    }

    fn volume_db(&self) -> f32 {
        f32::from_bits(self.volume_bits.load(Ordering::Relaxed))
    }
}

/// A speaker that does not exist: a thread drains the queue at real-time speed and keeps the
/// played audio in memory for inspection. Used by tests and the end-to-end benchmark.
pub struct VirtualSpeaker {
    ring: Arc<RingPlayback>,
    captured: Arc<Mutex<Vec<f32>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl VirtualSpeaker {
    /// Starts the drain thread at `rate` Hz.
    pub fn start(rate: u32) -> Result<Self> {
        let ring = Arc::new(RingPlayback::new(rate)?);
        let captured = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let (r, c, s) = (ring.clone(), captured.clone(), stop.clone());
        let period = Duration::from_millis(10);
        let chunk = (rate / 100) as usize;
        let thread = std::thread::spawn(move || {
            let mut next = std::time::Instant::now();
            let mut buf = vec![0.0f32; chunk];
            while !s.load(Ordering::Relaxed) {
                r.pull(&mut buf);
                lock(&c).extend_from_slice(&buf);
                next += period;
                let now = std::time::Instant::now();
                if next > now {
                    std::thread::sleep(next - now);
                } else {
                    next = now;
                }
            }
        });
        Ok(Self {
            ring,
            captured,
            stop,
            thread: Some(thread),
        })
    }

    /// The sink to give to the engine.
    pub fn sink(&self) -> Arc<RingPlayback> {
        self.ring.clone()
    }

    /// Everything the speaker emitted so far (silence included), at device rate.
    pub fn captured(&self) -> Vec<f32> {
        lock(&self.captured).clone()
    }
}

impl Drop for VirtualSpeaker {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assembler_produces_exact_frames_from_stereo_48k() {
        let mut a = FrameAssembler::new(48_000, 2).unwrap();
        let block = vec![0.1f32; 960 * 2]; // 20 ms stereo
        let mut frames = 0;
        for _ in 0..50 {
            for f in a.push(&block).unwrap() {
                assert_eq!(f.len(), FRAME_SAMPLES);
                frames += 1;
            }
        }
        assert!((95..=100).contains(&frames), "{frames} frames");
    }

    #[test]
    fn buffer_source_delivers_then_ends() {
        let mut s = BufferSource::new(&vec![0.5; 400], false);
        s.start().unwrap();
        let t = Duration::from_millis(5);
        assert!(matches!(s.next_frame(t).unwrap(), CaptureEvent::Frame(_)));
        assert!(matches!(s.next_frame(t).unwrap(), CaptureEvent::Frame(_)));
        assert!(matches!(s.next_frame(t).unwrap(), CaptureEvent::Frame(_)));
        assert_eq!(s.next_frame(t).unwrap(), CaptureEvent::Ended);
    }

    #[test]
    fn stopped_source_times_out_instead_of_delivering() {
        let mut s = BufferSource::new(&vec![0.5; 400], false);
        assert_eq!(
            s.next_frame(Duration::from_millis(1)).unwrap(),
            CaptureEvent::Timeout
        );
        assert_eq!(s.remaining_frames(), 3);
    }

    #[test]
    fn realtime_source_is_paced() {
        let mut s = BufferSource::new(&vec![0.5; 160 * 10], true);
        s.start().unwrap();
        let t0 = std::time::Instant::now();
        let mut frames = 0;
        loop {
            match s.next_frame(Duration::from_millis(5)).unwrap() {
                CaptureEvent::Frame(_) => frames += 1,
                CaptureEvent::Ended => break,
                CaptureEvent::Timeout => {}
            }
        }
        let el = t0.elapsed().as_millis();
        assert_eq!(frames, 10);
        // Never faster than real time: at least nine 10 ms gaps. A loaded CI runner may oversleep
        // by a lot, so the upper bound only catches a hang.
        assert!((90..5_000).contains(&el), "10 frames took {el} ms");
    }

    #[test]
    fn ring_queues_pulls_and_reports_stats() {
        let r = RingPlayback::new(16_000).unwrap();
        r.enqueue(&vec![0.5; 320], 16_000).unwrap();
        assert_eq!(r.stats().queued_samples, 320);
        let mut out = vec![1.0; 160];
        r.pull(&mut out);
        assert!(out.iter().all(|s| (*s - 0.5).abs() < 1e-6));
        assert_eq!(r.stats().played_samples, 160);
        let mut out = vec![1.0; 320];
        r.pull(&mut out);
        assert!(out[..160].iter().all(|s| *s == 0.5));
        assert!(
            out[160..].iter().all(|s| *s == 0.0),
            "underrun must give silence"
        );
    }

    #[test]
    fn flush_empties_queue_immediately() {
        let r = RingPlayback::new(16_000).unwrap();
        r.enqueue(&vec![0.5; 16_000], 16_000).unwrap();
        r.flush();
        assert_eq!(r.stats().queued_samples, 0);
        let mut out = vec![1.0; 160];
        r.pull(&mut out);
        assert!(out.iter().all(|s| *s == 0.0));
    }

    #[test]
    fn volume_scales_and_clamps() {
        let r = RingPlayback::new(16_000).unwrap();
        r.set_volume_db(-6.0);
        r.enqueue(&vec![0.5; 160], 16_000).unwrap();
        let mut out = vec![0.0; 160];
        r.pull(&mut out);
        assert!((out[0] - 0.25).abs() < 0.01);
        r.set_volume_db(100.0);
        assert_eq!(r.volume_db(), 6.0);
        r.set_volume_db(f32::NAN);
        assert_eq!(r.volume_db(), 0.0);
    }

    #[test]
    fn enqueue_resamples_other_rates() {
        let r = RingPlayback::new(48_000).unwrap();
        r.enqueue(&vec![0.3; 22_050], 22_050).unwrap();
        let q = r.stats().queued_samples as i64;
        assert!((q - 48_000).abs() < 2_000, "queued {q}");
    }

    #[test]
    fn queue_is_bounded() {
        let r = RingPlayback::new(8_000).unwrap();
        r.enqueue(&vec![0.0; 8_000 * 59], 8_000).unwrap();
        assert!(r.enqueue(&vec![0.0; 8_000 * 2], 8_000).is_err());
    }

    #[test]
    fn reference_tap_follows_playback_and_is_bounded() {
        let r = RingPlayback::new(16_000).unwrap();
        r.enqueue(&vec![0.4; 1600], 16_000).unwrap();
        let mut out = vec![0.0; 1600];
        r.pull(&mut out);
        let reference = r.take_reference();
        assert_eq!(reference.len(), 1600);
        assert!((reference[800] - 0.4).abs() < 1e-6);
        assert!(r.take_reference().is_empty());
        for _ in 0..100 {
            r.pull(&mut out);
        }
        assert!(r.take_reference().len() <= 32_000);
    }

    #[test]
    fn virtual_speaker_plays_in_real_time() {
        let sp = VirtualSpeaker::start(16_000).unwrap();
        sp.sink().enqueue(&vec![0.2; 3200], 16_000).unwrap();
        // 3200 samples are 200 ms of audio: not drained at once ...
        std::thread::sleep(Duration::from_millis(50));
        assert!(
            sp.sink().stats().queued_samples > 0,
            "drained faster than real time"
        );
        // ... but drained eventually. A loaded CI runner can delay the drain thread by far more
        // than the audio is long, so wait for it instead of sleeping a fixed time.
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while sp.sink().stats().queued_samples > 0 && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(sp.sink().stats().queued_samples, 0);
        let cap = sp.captured();
        assert!(cap.iter().filter(|s| **s > 0.1).count() >= 3000);
    }
}
