//! Running the PDF parser in a separate process.
//!
//! PDF parsers are large and have crashed or hung on malformed files. Sky's
//! release build aborts on panic, so a parser bug inside the app would close
//! it. Instead the app starts a helper process, sends the file bytes on its
//! standard input and reads the extracted sections from its standard output.
//! The helper has no other access: it is given no path. A helper that
//! crashes, hangs (60 s) or prints too much (32 MB) is killed and the file is
//! reported as failed.
//!
//! The helper is either the `sky-extract` binary of this crate or the Sky
//! executable itself started with an argument that calls
//! [`extract_helper_main`] before anything else.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::chunk::Section;
use super::extract::{self, Format};
use crate::engine::MemoryEngine;

const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_OUTPUT: usize = 32 * 1024 * 1024;

/// How PDF files are read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Extractor {
    /// No helper: PDF files are skipped with an explanation.
    #[default]
    None,
    /// `program args… pdf` with the file on stdin.
    Helper { program: PathBuf, args: Vec<String> },
}

#[derive(Serialize, Deserialize)]
struct Reply {
    ok: bool,
    error: Option<String>,
    sections: Vec<(String, String)>,
}

/// Entry point of the helper process. `args` are the command-line arguments
/// after the program name and any prefix arguments, starting with the format
/// name. Returns the process exit code.
pub fn extract_helper_main(mut args: impl Iterator<Item = String>) -> i32 {
    let Some(format) = args.next().and_then(|f| Format::parse(&f)) else {
        eprintln!("usage: <helper> <format> < input");
        return 2;
    };
    let mut bytes = Vec::new();
    if std::io::stdin()
        .take(format.max_bytes() + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return 3;
    }
    let reply = match extract::sections(format, &bytes) {
        Ok(sections) => Reply {
            ok: true,
            error: None,
            sections: sections.into_iter().map(|s| (s.loc, s.text)).collect(),
        },
        Err(e) => Reply {
            ok: false,
            error: Some(e),
            sections: Vec::new(),
        },
    };
    let mut out = std::io::stdout().lock();
    if serde_json::to_writer(&mut out, &reply).is_err() || out.flush().is_err() {
        return 4;
    }
    0
}

impl MemoryEngine {
    pub(crate) fn extractor_available(&self) -> bool {
        !matches!(
            *self.extractor.read().unwrap_or_else(|e| e.into_inner()),
            Extractor::None
        )
    }

    pub(crate) fn run_pdf_extractor(&self, bytes: &[u8]) -> Result<Vec<Section>, String> {
        let Extractor::Helper { program, args } = self
            .extractor
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        else {
            return Err("no extractor".into());
        };
        let mut child = Command::new(&program)
            .args(&args)
            .arg(Format::Pdf.as_str())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("could not start the PDF extractor: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("no stdin")?;
        let data = bytes.to_vec();
        let writer = std::thread::spawn(move || {
            let _ = stdin.write_all(&data);
        });
        let mut stdout = child.stdout.take().ok_or("no stdout")?;
        let reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = (&mut stdout)
                .take(MAX_OUTPUT as u64 + 1)
                .read_to_end(&mut buf);
            buf
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(s)) => break Some(s),
                Ok(None) if start.elapsed() > TIMEOUT => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
                Err(e) => return Err(format!("extractor error: {e}")),
            }
        };
        let _ = writer.join();
        let out = reader.join().unwrap_or_default();
        let Some(status) = status else {
            return Err("the PDF extractor took too long and was stopped".into());
        };
        if !status.success() {
            return Err("the PDF extractor crashed on this file".into());
        }
        if out.len() > MAX_OUTPUT {
            return Err("the PDF produced too much text".into());
        }
        let reply: Reply = serde_json::from_slice(&out)
            .map_err(|_| "the PDF extractor returned garbage".to_string())?;
        if reply.ok {
            Ok(reply
                .sections
                .into_iter()
                .map(|(loc, text)| Section { loc, text })
                .collect())
        } else {
            Err(reply.error.unwrap_or_else(|| "unknown error".into()))
        }
    }
}
