//! Text-to-speech interface, voice descriptors and the external phonemizer used by Piper voices.

use crate::error::{Result, VoiceError};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A selectable voice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Voice {
    /// Stable id, unique across models (`<model-id>/<speaker>`).
    pub id: String,
    /// Display name.
    pub name: String,
    /// BCP-47 language tag the voice speaks.
    pub language: String,
    /// Catalog id of the model that provides it.
    pub model_id: String,
    /// Speaker index inside the model.
    pub speaker: i32,
}

/// Per-utterance synthesis options.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeakOptions {
    /// Speaker index of the voice.
    pub speaker: i32,
    /// Speed factor, 1.0 = normal. Clamped to 0.5..=2.0 by implementations.
    pub speed: f32,
}

impl Default for SpeakOptions {
    fn default() -> Self {
        Self {
            speaker: 0,
            speed: 1.0,
        }
    }
}

/// Receives synthesized audio as it is produced. Return `false` to stop synthesis early.
pub type ChunkSink = Box<dyn FnMut(&[f32]) -> bool + Send + 'static>;

/// A text-to-speech engine.
pub trait Synthesizer: Send {
    /// Short identifier, e.g. `piper-de_DE-thorsten-medium`.
    fn name(&self) -> &str;
    /// Output sample rate of the produced audio.
    fn sample_rate(&self) -> u32;
    /// Voices this engine can speak with.
    fn voices(&self) -> Vec<Voice>;
    /// Synthesizes `text`, calling `sink` for every produced chunk. Returns the number of
    /// samples produced; stops early (without error) when `sink` returns `false`.
    fn synthesize(&mut self, text: &str, opts: &SpeakOptions, sink: ChunkSink) -> Result<usize>;
}

/// Clamps a user speed value into the range models handle well.
pub fn clamp_speed(speed: f32) -> f32 {
    if speed.is_finite() {
        speed.clamp(0.5, 2.0)
    } else {
        1.0
    }
}

/// Converts text to eSpeak-NG IPA phonemes by running the `espeak-ng` program.
///
/// Piper voices were trained on eSpeak phonemes. eSpeak NG is GPL-3.0, so Sky does not link
/// it: it is started as a separate program that the user installs, text goes in through
/// standard input and phonemes come back through standard output. Without the program,
/// Piper voices are unavailable and the rest of the voice engine keeps working.
#[derive(Debug, Clone)]
pub struct EspeakPhonemizer {
    program: String,
    voice: String,
    timeout: Duration,
}

impl EspeakPhonemizer {
    /// `voice` is an eSpeak voice name such as `de` or `en-us`.
    pub fn new(program: impl Into<String>, voice: impl Into<String>) -> Result<Self> {
        let voice = voice.into();
        if voice.is_empty()
            || !voice
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        {
            return Err(VoiceError::Config(format!(
                "invalid espeak voice {voice:?}"
            )));
        }
        Ok(Self {
            program: program.into(),
            voice,
            timeout: Duration::from_secs(5),
        })
    }

    /// True if the program can be started.
    pub fn available(program: &str) -> bool {
        Command::new(program)
            .arg("--version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    fn run(&self, text: &str) -> Result<String> {
        let mut child = Command::new(&self.program)
            .args(["-q", "--ipa", "--stdin", "-v", &self.voice])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| {
                VoiceError::Unsupported(format!(
                    "cannot start `{}` ({e}); install eSpeak NG to use Piper voices",
                    self.program
                ))
            })?;
        // Write on a helper thread: with long input both pipes can fill up
        // (espeak blocks writing its output while we block writing its input)
        // if one thread did both in turn. Dropping the handle at the end of
        // the thread closes stdin. If the child exits or is killed early the
        // write fails and the thread ends; that error is not interesting.
        let writer = child.stdin.take().map(|mut stdin| {
            let text = text.to_owned();
            std::thread::spawn(move || {
                let _ = stdin.write_all(text.as_bytes());
            })
        });
        // Read on a helper thread so the timeout can be enforced.
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| VoiceError::Backend("no stdout".into()))?;
        let reader = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = std::io::Read::read_to_string(&mut stdout, &mut s);
            s
        });
        let start = Instant::now();
        loop {
            match child.try_wait()? {
                Some(status) if status.success() => break,
                Some(status) => {
                    return Err(VoiceError::Backend(format!(
                        "espeak-ng exited with {status}"
                    )))
                }
                None if start.elapsed() > self.timeout => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(VoiceError::Backend("espeak-ng timed out".into()));
                }
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        if let Some(writer) = writer {
            let _ = writer.join();
        }
        reader
            .join()
            .map_err(|_| VoiceError::Backend("phonemizer reader panicked".into()))
    }

    /// Phonemizes one sentence. Punctuation that shapes intonation is kept in place.
    /// Returns Unicode codepoints, the input format of Piper-style models.
    pub fn phonemize(&self, sentence: &str) -> Result<Vec<i32>> {
        let mut out: Vec<i32> = Vec::new();
        let mut segment = String::new();
        let flush = |seg: &mut String, punct: Option<char>, out: &mut Vec<i32>| -> Result<()> {
            let t = seg.trim();
            if !t.is_empty() {
                let ipa = self.run(t)?;
                let ipa: String = ipa.split_whitespace().collect::<Vec<_>>().join(" ");
                out.extend(ipa.chars().map(|c| c as i32));
            }
            if let Some(p) = punct {
                out.push(p as i32);
            }
            seg.clear();
            Ok(())
        };
        for c in sentence.chars() {
            if matches!(c, ',' | '.' | ';' | ':' | '!' | '?') {
                flush(&mut segment, Some(c), &mut out)?;
                out.push(' ' as i32);
            } else {
                segment.push(c);
            }
        }
        flush(&mut segment, None, &mut out)?;
        while out.last() == Some(&(' ' as i32)) {
            out.pop();
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speed_is_clamped_and_nan_safe() {
        assert_eq!(clamp_speed(5.0), 2.0);
        assert_eq!(clamp_speed(0.1), 0.5);
        assert_eq!(clamp_speed(f32::NAN), 1.0);
        assert_eq!(clamp_speed(1.2), 1.2);
    }

    #[test]
    fn voice_names_are_validated() {
        assert!(EspeakPhonemizer::new("espeak-ng", "de").is_ok());
        assert!(EspeakPhonemizer::new("espeak-ng", "en-us").is_ok());
        assert!(EspeakPhonemizer::new("espeak-ng", "de; rm -rf /").is_err());
        assert!(EspeakPhonemizer::new("espeak-ng", "").is_err());
    }

    #[test]
    fn missing_program_is_reported_as_unsupported() {
        let p = EspeakPhonemizer::new("sky-no-such-program-xyz", "de").unwrap();
        assert!(matches!(
            p.phonemize("Hallo"),
            Err(VoiceError::Unsupported(_))
        ));
        assert!(!EspeakPhonemizer::available("sky-no-such-program-xyz"));
    }

    #[test]
    fn real_espeak_when_installed() {
        if !EspeakPhonemizer::available("espeak-ng") {
            eprintln!("espeak-ng not installed; skipping");
            return;
        }
        let p = EspeakPhonemizer::new("espeak-ng", "de").unwrap();
        let cps = p.phonemize("Guten Tag, wie geht es dir?").unwrap();
        let s: String = cps
            .iter()
            .filter_map(|&c| char::from_u32(c as u32))
            .collect();
        assert!(s.contains(','), "{s}");
        assert!(s.ends_with('?'), "{s}");
        assert!(s.contains('ˈ'), "stress marks expected: {s}");
        // Shell metacharacters travel as data through stdin, never through a shell.
        assert!(p.phonemize("a; echo hacked > /tmp/sky_pwned $(id)").is_ok());
        assert!(!std::path::Path::new("/tmp/sky_pwned").exists());
    }

    /// A program that never reads its input: a blocking write on the calling
    /// thread would hang forever, past the timeout.
    #[cfg(unix)]
    #[test]
    fn a_program_that_ignores_its_input_times_out_instead_of_blocking() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("deaf-espeak");
        std::fs::write(&script, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut p = EspeakPhonemizer::new(script.to_string_lossy(), "en").unwrap();
        p.timeout = Duration::from_millis(500);
        // Several pipe buffers (64 KiB each) of input without punctuation.
        let text = "hello world ".repeat(40_000);
        let started = Instant::now();
        let err = p.phonemize(&text).unwrap_err();
        assert!(err.to_string().contains("timed out"), "{err}");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn long_input_is_phonemized_through_the_pipes() {
        if !EspeakPhonemizer::available("espeak-ng") {
            eprintln!("espeak-ng not installed; skipping");
            return;
        }
        let mut p = EspeakPhonemizer::new("espeak-ng", "en").unwrap();
        p.timeout = Duration::from_secs(20);
        // One segment without punctuation (the phonemizer starts one espeak
        // process per segment): more than a pipe buffer in and out.
        let text = "hello world ".repeat(8_000);
        let cps = p.phonemize(&text).unwrap();
        assert!(cps.len() > 64 * 1024, "{}", cps.len());
    }
}
