//! OCR through a locally installed Tesseract executable.
//!
//! The image is passed on standard input as a PGM; no file is written and
//! no shell is involved. Tesseract is optional: without it, OCR actions fail
//! with `Unsupported` and everything else works.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::action::Capability;
use crate::backend::{Ctx, OcrEngine, OcrWord};
use crate::error::{AutomationError, Result};
use crate::geometry::Rect;
use crate::image::CapturedImage;

/// Output larger than this is treated as an error.
const MAX_OUTPUT: usize = 8 * 1024 * 1024;

pub struct TesseractCli {
    exe: PathBuf,
    language: String,
}

impl TesseractCli {
    /// Uses `exe` with the given language (`eng`, `deu`, `eng+deu`, ...).
    pub fn new(exe: PathBuf, language: &str) -> Result<Self> {
        let ok = !language.is_empty()
            && language.len() <= 64
            && language
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '_' || c == '+');
        if !ok {
            return Err(AutomationError::Invalid(format!(
                "invalid OCR language {language:?}"
            )));
        }
        Ok(Self {
            exe,
            language: language.to_string(),
        })
    }

    /// Finds `tesseract` in its usual install locations first and on `PATH`
    /// only as a last resort. A writable folder early in `PATH` must not be
    /// able to decide which program reads the user's screen text; the
    /// location that was chosen is available through [`Self::path`] so
    /// Settings can show it.
    pub fn detect(language: &str) -> Option<Self> {
        let exe = Self::find_executable(std::env::var_os("PATH").as_deref())?;
        Self::new(exe, language).ok()
    }

    /// Path of the Tesseract program in use.
    pub fn path(&self) -> &Path {
        &self.exe
    }

    fn find_executable(path_var: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
        let name = if cfg!(windows) {
            "tesseract.exe"
        } else {
            "tesseract"
        };
        let mut candidates: Vec<PathBuf> = [
            r"C:\Program Files\Tesseract-OCR\tesseract.exe",
            "/opt/homebrew/bin/tesseract",
            "/usr/local/bin/tesseract",
            "/usr/bin/tesseract",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        candidates.extend(
            path_var
                .map(|p| {
                    std::env::split_paths(p)
                        .map(|d| d.join(name))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default(),
        );
        candidates.into_iter().find(|p| is_executable(p))
    }
}

fn is_executable(p: &Path) -> bool {
    p.is_file()
}

/// Nearest-neighbour upscale of a PGM body; small screen text is read much
/// more reliably at twice the size.
fn upscale_gray(gray: &[u8], w: usize, h: usize, f: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(gray.len() * f * f);
    for y in 0..h * f {
        let row = &gray[(y / f) * w..(y / f) * w + w];
        for &v in row {
            out.extend(std::iter::repeat_n(v, f));
        }
    }
    out
}

/// Parses Tesseract's TSV output into words.
pub fn parse_tsv(tsv: &str, scale: u32) -> Vec<OcrWord> {
    let scale = scale.max(1);
    tsv.lines()
        .skip(1)
        .filter_map(|line| {
            let cols: Vec<&str> = line.splitn(12, '\t').collect();
            if cols.len() != 12 || cols[0] != "5" {
                return None;
            }
            let num = |i: usize| cols[i].trim().parse::<i64>().ok();
            let conf: f32 = cols[10].trim().parse().ok()?;
            let text = cols[11].trim();
            if text.is_empty() || conf < 0.0 {
                return None;
            }
            let s = i64::from(scale);
            Some(OcrWord {
                text: text.to_string(),
                bounds: Rect::new(
                    (num(6)? / s) as i32,
                    (num(7)? / s) as i32,
                    (num(8)? / s).max(0) as u32,
                    (num(9)? / s).max(0) as u32,
                ),
                confidence: (conf / 100.0).clamp(0.0, 1.0),
            })
        })
        .collect()
}

impl OcrEngine for TesseractCli {
    fn name(&self) -> &str {
        "tesseract"
    }

    fn recognize(&self, ctx: &Ctx, image: &CapturedImage) -> Result<Vec<OcrWord>> {
        ctx.require(Capability::ScreenCapture)?;
        let (w, h) = (image.width as usize, image.height as usize);
        if w == 0 || h == 0 {
            return Ok(Vec::new());
        }
        let scale = if h < 1200 && w < 4000 { 2 } else { 1 };
        let pgm = image.to_pgm();
        let header_len = pgm.len() - w * h;
        let body = if scale > 1 {
            upscale_gray(&pgm[header_len..], w, h, scale)
        } else {
            pgm[header_len..].to_vec()
        };
        let mut input = format!("P5\n{} {}\n255\n", w * scale, h * scale).into_bytes();
        input.extend_from_slice(&body);

        let mut child = Command::new(&self.exe)
            .args([
                "stdin",
                "stdout",
                "-l",
                &self.language,
                "--psm",
                "11",
                "tsv",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| AutomationError::Backend(format!("cannot start tesseract: {e}")))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| AutomationError::backend("no stdin"))?;
        let writer = std::thread::spawn(move || stdin.write_all(&input));
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| AutomationError::backend("no stdout"))?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let r = (&mut stdout)
                .take(MAX_OUTPUT as u64 + 1)
                .read_to_end(&mut buf);
            r.map(|_| buf)
        });

        let status = loop {
            if let Err(e) = ctx.check() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
            match child.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(e) => return Err(AutomationError::backend(e)),
            }
        };
        let _ = writer.join();
        let out = reader
            .join()
            .map_err(|_| AutomationError::backend("tesseract reader panicked"))?
            .map_err(AutomationError::backend)?;
        if !status.success() {
            return Err(AutomationError::Backend(format!(
                "tesseract failed ({status})"
            )));
        }
        if out.len() > MAX_OUTPUT {
            return Err(AutomationError::backend("tesseract output too large"));
        }
        Ok(parse_tsv(&String::from_utf8_lossy(&out), scale as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_locations_win_over_a_program_found_on_path() {
        let dir = tempfile::tempdir().unwrap();
        let name = if cfg!(windows) {
            "tesseract.exe"
        } else {
            "tesseract"
        };
        let fake = dir.path().join(name);
        std::fs::write(&fake, b"not the real thing").unwrap();
        let path_var = std::env::join_paths([dir.path()]).unwrap();

        let found = TesseractCli::find_executable(Some(&path_var)).unwrap();
        let fixed_install_exists = [
            r"C:\Program Files\Tesseract-OCR\tesseract.exe",
            "/opt/homebrew/bin/tesseract",
            "/usr/local/bin/tesseract",
            "/usr/bin/tesseract",
        ]
        .iter()
        .any(|p| Path::new(p).is_file());
        if fixed_install_exists {
            assert_ne!(
                found, fake,
                "a program on PATH must not beat the install location"
            );
        } else {
            assert_eq!(found, fake, "PATH is still the fallback");
        }
        // Without any PATH, only the fixed locations are considered.
        assert_ne!(TesseractCli::find_executable(None), Some(fake));
    }

    #[test]
    fn parses_tsv_words_and_scales_back() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
                   1\t1\t0\t0\t0\t0\t0\t0\t400\t100\t-1\t\n\
                   5\t1\t1\t1\t1\t1\t20\t40\t60\t20\t96.5\tHello\n\
                   5\t1\t1\t1\t1\t2\t90\t40\t70\t20\t91\tWorld\n\
                   5\t1\t1\t1\t1\t3\t90\t40\t70\t20\t-1\t \n";
        let words = parse_tsv(tsv, 2);
        assert_eq!(words.len(), 2);
        assert_eq!(words[0].text, "Hello");
        assert_eq!(words[0].bounds, Rect::new(10, 20, 30, 10));
        assert!((words[0].confidence - 0.965).abs() < 1e-6);
    }

    #[test]
    fn language_is_validated() {
        assert!(TesseractCli::new("tesseract".into(), "eng+deu").is_ok());
        assert!(TesseractCli::new("tesseract".into(), "eng; rm").is_err());
        assert!(TesseractCli::new("tesseract".into(), "").is_err());
    }

    #[test]
    fn upscale_doubles() {
        let g = upscale_gray(&[1, 2, 3, 4], 2, 2, 2);
        assert_eq!(g, vec![1, 1, 2, 2, 1, 1, 2, 2, 3, 3, 4, 4, 3, 3, 4, 4]);
    }
}
