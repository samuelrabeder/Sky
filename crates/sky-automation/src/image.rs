//! Captured screen images.

use serde::{Deserialize, Serialize};

use crate::error::{AutomationError, Result};
use crate::geometry::Rect;

/// Largest capture the engine accepts (pixels), about 8K × 4K.
pub const MAX_CAPTURE_PIXELS: u64 = 7680 * 4320;

/// An RGBA image of a screen region. `origin` is the captured rectangle on
/// the virtual desktop. Pixel data is screen content: untrusted, sensitive
/// data that must not leave the machine without consent.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapturedImage {
    pub origin: Rect,
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA, 4 bytes per pixel. Not serialised; use [`to_png`].
    ///
    /// [`to_png`]: CapturedImage::to_png
    #[serde(skip)]
    pub rgba: Vec<u8>,
}

impl std::fmt::Debug for CapturedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CapturedImage")
            .field("origin", &self.origin)
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl CapturedImage {
    /// Builds an image, checking that the buffer size matches.
    pub fn new(origin: Rect, width: u32, height: u32, rgba: Vec<u8>) -> Result<Self> {
        let expected = u64::from(width) * u64::from(height) * 4;
        if rgba.len() as u64 != expected {
            return Err(AutomationError::Backend(format!(
                "image buffer has {} bytes, expected {expected}",
                rgba.len()
            )));
        }
        Ok(Self {
            origin,
            width,
            height,
            rgba,
        })
    }

    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let i = ((y as usize) * (self.width as usize) + x as usize) * 4;
        self.rgba.get(i..i + 4).map(|p| [p[0], p[1], p[2], p[3]])
    }

    /// Encodes as PNG.
    pub fn to_png(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, self.width, self.height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header().map_err(AutomationError::backend)?;
            w.write_image_data(&self.rgba)
                .map_err(AutomationError::backend)?;
        }
        Ok(out)
    }

    /// Writes a binary PGM (grayscale) image, the simplest format external
    /// OCR tools accept.
    pub fn to_pgm(&self) -> Vec<u8> {
        let mut out = format!("P5\n{} {}\n255\n", self.width, self.height).into_bytes();
        out.reserve(self.rgba.len() / 4);
        for p in self.rgba.as_chunks::<4>().0 {
            // ITU-R BT.601 luma, integer arithmetic.
            let y = (299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2])) / 1000;
            out.push(y as u8);
        }
        out
    }

    /// Fraction of pixels (0.0–1.0) whose RGB differs by more than
    /// `threshold` in any channel. Images of different sizes count as fully
    /// changed.
    pub fn diff_fraction(&self, other: &CapturedImage, threshold: u8) -> f64 {
        if self.width != other.width || self.height != other.height || self.rgba.is_empty() {
            return 1.0;
        }
        let changed = self
            .rgba
            .as_chunks::<4>()
            .0
            .iter()
            .zip(other.rgba.as_chunks::<4>().0)
            .filter(|(a, b)| (0..3).any(|i| a[i].abs_diff(b[i]) > threshold))
            .count();
        changed as f64 / (self.rgba.len() / 4) as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, c: [u8; 4]) -> CapturedImage {
        let rgba = c
            .iter()
            .copied()
            .cycle()
            .take((w * h * 4) as usize)
            .collect();
        CapturedImage::new(Rect::new(0, 0, w, h), w, h, rgba).unwrap()
    }

    #[test]
    fn buffer_size_is_checked() {
        assert!(CapturedImage::new(Rect::new(0, 0, 2, 2), 2, 2, vec![0; 15]).is_err());
    }

    #[test]
    fn diff_and_png() {
        let a = solid(4, 4, [10, 10, 10, 255]);
        let mut b = a.clone();
        b.rgba[0] = 200;
        assert_eq!(a.diff_fraction(&a, 0), 0.0);
        assert!((a.diff_fraction(&b, 8) - 1.0 / 16.0).abs() < 1e-9);
        assert_eq!(a.diff_fraction(&solid(2, 2, [0; 4]), 0), 1.0);
        let png = a.to_png().unwrap();
        assert_eq!(&png[1..4], b"PNG");
        let pgm = a.to_pgm();
        assert!(pgm.starts_with(b"P5\n4 4\n255\n"));
        assert_eq!(pgm.len(), "P5\n4 4\n255\n".len() + 16);
        assert_eq!(a.pixel(3, 3), Some([10, 10, 10, 255]));
        assert_eq!(a.pixel(4, 0), None);
    }
}
