//! Change gating and adaptive capture interval for screen frames.
//!
//! Sending every captured frame to a vision model is slow and, for remote
//! models, expensive. The gate reduces a frame to a small grid of average
//! luminance values (a few hundred bytes), compares it with the last frame it
//! let through and only forwards a frame when enough of the screen changed
//! *and* the screen has settled (two consecutive frames agree), so a frame
//! taken mid-animation is not sent. While nothing changes, the capture
//! interval doubles up to a maximum; any change resets it.
//!
//! Frames are 8-bit, 4 bytes per pixel (RGBA or BGRA: the luminance weights
//! of R and B differ, but the gate only compares frames of the same source).

use std::time::{Duration, Instant};

/// A borrowed frame buffer.
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    pub width: u32,
    pub height: u32,
    /// Bytes per row; at least `width * 4`.
    pub stride: usize,
    pub data: &'a [u8],
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameError {
    Empty,
    BufferTooSmall { needed: usize, got: usize },
}

impl std::fmt::Display for FrameError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Empty => write!(f, "frame has no pixels"),
            Self::BufferTooSmall { needed, got } => {
                write!(f, "frame buffer has {got} bytes, needs {needed}")
            }
        }
    }
}

impl std::error::Error for FrameError {}

/// Grid of average luminance values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub cols: u32,
    pub rows: u32,
    pub cells: Vec<u8>,
}

/// Samples per cell axis; 8x8 samples per cell is enough to catch text
/// changes in a 64x36 grid at 1080p while touching ~1 % of the pixels.
const SAMPLES: u32 = 8;

/// Reduces `frame` to a `cols` x `rows` luminance grid by sampling.
pub fn signature(frame: &Frame<'_>, cols: u32, rows: u32) -> Result<Signature, FrameError> {
    if frame.width == 0 || frame.height == 0 || cols == 0 || rows == 0 {
        return Err(FrameError::Empty);
    }
    let needed = frame.stride * (frame.height as usize - 1) + frame.width as usize * 4;
    if frame.data.len() < needed || frame.stride < frame.width as usize * 4 {
        return Err(FrameError::BufferTooSmall {
            needed,
            got: frame.data.len(),
        });
    }
    let mut cells = Vec::with_capacity((cols * rows) as usize);
    for r in 0..rows {
        for c in 0..cols {
            let mut sum = 0u32;
            for sy in 0..SAMPLES {
                let y = ((r * SAMPLES + sy) as u64 * frame.height as u64 / (rows * SAMPLES) as u64)
                    as usize;
                let row = &frame.data[y * frame.stride..];
                for sx in 0..SAMPLES {
                    let x = ((c * SAMPLES + sx) as u64 * frame.width as u64
                        / (cols * SAMPLES) as u64) as usize;
                    let p = &row[x * 4..x * 4 + 3];
                    // Integer Rec. 601 luma.
                    sum +=
                        (u32::from(p[0]) * 77 + u32::from(p[1]) * 150 + u32::from(p[2]) * 29) >> 8;
                }
            }
            cells.push((sum / (SAMPLES * SAMPLES)) as u8);
        }
    }
    Ok(Signature { cols, rows, cells })
}

/// Fraction of cells whose luminance differs by more than `threshold`.
/// Signatures of different shapes count as fully changed.
pub fn changed_fraction(a: &Signature, b: &Signature, threshold: u8) -> f32 {
    if a.cols != b.cols || a.rows != b.rows || a.cells.is_empty() {
        return 1.0;
    }
    let changed = a
        .cells
        .iter()
        .zip(&b.cells)
        .filter(|(x, y)| x.abs_diff(**y) > threshold)
        .count();
    changed as f32 / a.cells.len() as f32
}

#[derive(Debug, Clone, PartialEq)]
pub struct GateConfig {
    pub cols: u32,
    pub rows: u32,
    /// Per-cell luminance difference that counts as a change.
    pub cell_threshold: u8,
    /// Share of cells that must change before a frame is sent.
    pub min_changed: f32,
    pub base_interval: Duration,
    pub max_interval: Duration,
    /// Send a changing screen anyway after this long (videos, spinners).
    pub max_settle: Duration,
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            cols: 64,
            rows: 36,
            cell_threshold: 10,
            min_changed: 0.005,
            base_interval: Duration::from_millis(250),
            max_interval: Duration::from_secs(4),
            max_settle: Duration::from_millis(1500),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum GateDecision {
    /// Forward this frame. `changed` is the share of cells that differ from
    /// the last forwarded frame (1.0 for the first frame).
    Send { changed: f32 },
    /// The screen changed but is still moving; capture again soon.
    Settling,
    /// Nothing relevant changed.
    Skip,
}

#[derive(Debug, Clone)]
pub struct FrameGate {
    cfg: GateConfig,
    last_sent: Option<Signature>,
    previous: Option<Signature>,
    change_started: Option<Instant>,
    interval: Duration,
    pub frames_seen: u64,
    pub frames_sent: u64,
}

impl FrameGate {
    pub fn new(cfg: GateConfig) -> Self {
        let interval = cfg.base_interval;
        Self {
            cfg,
            last_sent: None,
            previous: None,
            change_started: None,
            interval,
            frames_seen: 0,
            frames_sent: 0,
        }
    }

    /// How long to wait before capturing the next frame.
    pub fn next_interval(&self) -> Duration {
        self.interval
    }

    /// Forgets the reference frame, e.g. after the user switched apps, so the
    /// next frame is sent.
    pub fn reset(&mut self) {
        self.last_sent = None;
        self.previous = None;
        self.change_started = None;
        self.interval = self.cfg.base_interval;
    }

    pub fn observe(&mut self, frame: &Frame<'_>, now: Instant) -> Result<GateDecision, FrameError> {
        let sig = signature(frame, self.cfg.cols, self.cfg.rows)?;
        self.frames_seen += 1;
        let decision = self.decide(&sig, now);
        if let GateDecision::Send { .. } = decision {
            self.frames_sent += 1;
            self.last_sent = Some(sig.clone());
            self.change_started = None;
        }
        self.previous = Some(sig);
        Ok(decision)
    }

    fn decide(&mut self, sig: &Signature, now: Instant) -> GateDecision {
        let t = self.cfg.cell_threshold;
        let Some(reference) = &self.last_sent else {
            self.interval = self.cfg.base_interval;
            return GateDecision::Send { changed: 1.0 };
        };
        let changed = changed_fraction(reference, sig, t);
        if changed < self.cfg.min_changed {
            self.change_started = None;
            self.interval = (self.interval * 2).min(self.cfg.max_interval);
            return GateDecision::Skip;
        }
        self.interval = self.cfg.base_interval;
        let started = *self.change_started.get_or_insert(now);
        let settled = self
            .previous
            .as_ref()
            .is_some_and(|p| changed_fraction(p, sig, t) < self.cfg.min_changed);
        if settled || now.saturating_duration_since(started) >= self.cfg.max_settle {
            GateDecision::Send { changed }
        } else {
            GateDecision::Settling
        }
    }
}

/// Output size for a frame scaled down to at most `max_width` pixels wide,
/// keeping the aspect ratio. Vision models see diminishing returns above
/// roughly 1280 px for desktop UIs, and the token cost grows with area.
pub fn scaled_size(width: u32, height: u32, max_width: u32) -> (u32, u32) {
    if width <= max_width || width == 0 {
        return (width, height);
    }
    let h = (u64::from(height) * u64::from(max_width) / u64::from(width)).max(1) as u32;
    (max_width, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Img {
        w: u32,
        h: u32,
        px: Vec<u8>,
    }

    impl Img {
        fn new(w: u32, h: u32, v: u8) -> Self {
            Self {
                w,
                h,
                px: vec![v; (w * h * 4) as usize],
            }
        }
        fn rect(&mut self, x0: u32, y0: u32, x1: u32, y1: u32, v: u8) {
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * self.w + x) * 4) as usize;
                    self.px[i..i + 3].fill(v);
                }
            }
        }
        fn frame(&self) -> Frame<'_> {
            Frame {
                width: self.w,
                height: self.h,
                stride: self.w as usize * 4,
                data: &self.px,
            }
        }
    }

    #[test]
    fn signature_rejects_bad_buffers() {
        let f = Frame {
            width: 10,
            height: 10,
            stride: 40,
            data: &[0; 10],
        };
        assert!(matches!(
            signature(&f, 4, 4),
            Err(FrameError::BufferTooSmall { .. })
        ));
        let f = Frame {
            width: 0,
            height: 10,
            stride: 0,
            data: &[],
        };
        assert_eq!(signature(&f, 4, 4), Err(FrameError::Empty));
    }

    #[test]
    fn identical_frames_have_no_change() {
        let a = Img::new(320, 180, 30);
        let sa = signature(&a.frame(), 64, 36).unwrap();
        assert_eq!(changed_fraction(&sa, &sa, 10), 0.0);
    }

    #[test]
    fn small_dialog_is_detected() {
        let a = Img::new(1920, 1080, 30);
        let mut b = Img::new(1920, 1080, 30);
        b.rect(800, 400, 1100, 600, 230); // a 300x200 dialog
        let sa = signature(&a.frame(), 64, 36).unwrap();
        let sb = signature(&b.frame(), 64, 36).unwrap();
        let ch = changed_fraction(&sa, &sb, 10);
        assert!(ch > 0.02 && ch < 0.06, "{ch}");
    }

    #[test]
    fn gate_sends_first_then_skips_and_backs_off() {
        let img = Img::new(640, 360, 50);
        let mut g = FrameGate::new(GateConfig::default());
        let t0 = Instant::now();
        assert_eq!(
            g.observe(&img.frame(), t0).unwrap(),
            GateDecision::Send { changed: 1.0 }
        );
        let mut last = g.next_interval();
        for i in 1..10 {
            assert_eq!(
                g.observe(&img.frame(), t0 + Duration::from_secs(i))
                    .unwrap(),
                GateDecision::Skip
            );
            assert!(g.next_interval() >= last);
            last = g.next_interval();
        }
        assert_eq!(g.next_interval(), Duration::from_secs(4));
        assert_eq!((g.frames_seen, g.frames_sent), (10, 1));
    }

    #[test]
    fn gate_waits_for_screen_to_settle() {
        let base = Img::new(640, 360, 50);
        let mut mid = Img::new(640, 360, 50);
        mid.rect(0, 0, 320, 180, 120); // half-drawn
        let mut done = Img::new(640, 360, 50);
        done.rect(0, 0, 320, 360, 200);
        let mut g = FrameGate::new(GateConfig::default());
        let t0 = Instant::now();
        g.observe(&base.frame(), t0).unwrap();
        let ms = |n| t0 + Duration::from_millis(n);
        assert_eq!(
            g.observe(&mid.frame(), ms(250)).unwrap(),
            GateDecision::Settling
        );
        assert_eq!(g.next_interval(), Duration::from_millis(250));
        assert_eq!(
            g.observe(&done.frame(), ms(500)).unwrap(),
            GateDecision::Settling
        );
        match g.observe(&done.frame(), ms(750)).unwrap() {
            GateDecision::Send { changed } => assert!(changed > 0.3),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn constantly_changing_screen_is_sent_after_max_settle() {
        let mut g = FrameGate::new(GateConfig::default());
        let t0 = Instant::now();
        g.observe(&Img::new(320, 180, 0).frame(), t0).unwrap();
        let mut sent_at = None;
        for i in 1..20u64 {
            let img = Img::new(320, 180, (i * 40 % 250) as u8 + 5);
            if let GateDecision::Send { .. } = g
                .observe(&img.frame(), t0 + Duration::from_millis(i * 250))
                .unwrap()
            {
                sent_at = Some(i * 250);
                break;
            }
        }
        let at = sent_at.expect("sent eventually");
        assert!((1500..=1750).contains(&at), "{at}");
    }

    #[test]
    fn reset_forces_next_send() {
        let img = Img::new(64, 36, 9);
        let mut g = FrameGate::new(GateConfig::default());
        let t0 = Instant::now();
        g.observe(&img.frame(), t0).unwrap();
        g.reset();
        assert!(matches!(
            g.observe(&img.frame(), t0).unwrap(),
            GateDecision::Send { .. }
        ));
    }

    #[test]
    fn scaling() {
        assert_eq!(scaled_size(3840, 2160, 1280), (1280, 720));
        assert_eq!(scaled_size(1024, 768, 1280), (1024, 768));
        assert_eq!(scaled_size(0, 0, 1280), (0, 0));
    }

    #[test]
    fn padded_stride_is_supported() {
        let w = 100u32;
        let h = 50u32;
        let stride = 512usize;
        let data = vec![77u8; stride * h as usize];
        let f = Frame {
            width: w,
            height: h,
            stride,
            data: &data,
        };
        let s = signature(&f, 10, 5).unwrap();
        assert!(s.cells.iter().all(|&c| c == 76 || c == 77));
    }
}
