//! Offline voice control of Sky itself.
//!
//! Matches short utterances like "stopp", "lauter" or "say that again" without any model.
//! The commands only change how Sky speaks and listens. They never touch the desktop, files
//! or other applications, so recognizing one is always safe. Anything longer than a few words
//! is treated as a normal question and passed on to the assistant.

use crate::types::Language;
use serde::{Deserialize, Serialize};

/// A command that controls Sky's own voice behaviour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceCommand {
    /// Stop speaking and abort the running answer.
    Stop,
    /// Forget the current input and listen again.
    Cancel,
    /// Say the last answer again.
    Repeat,
    /// Increase the speech volume.
    VolumeUp,
    /// Decrease the speech volume.
    VolumeDown,
    /// Speak faster.
    SpeedUp,
    /// Speak slower.
    SpeedDown,
    /// Stop listening until push-to-talk is pressed again.
    MicOff,
}

/// Longest utterance (in words) that can be a command.
const MAX_WORDS: usize = 5;

const DE: &[(VoiceCommand, &[&str])] = &[
    (
        VoiceCommand::Stop,
        &[
            "stopp",
            "stop",
            "halt",
            "halt stopp",
            "halt an",
            "sei still",
            "ruhe",
            "ruhe bitte",
            "hoer auf",
            "hoer bitte auf",
            "aufhoeren",
            "bitte aufhoeren",
            "genug",
            "es reicht",
            "jetzt reichts",
            "sky stopp",
            "sky stop",
        ],
    ),
    (
        VoiceCommand::Cancel,
        &[
            "abbrechen",
            "abbruch",
            "vergiss es",
            "vergiss das",
            "doch nicht",
            "egal",
            "sky abbrechen",
        ],
    ),
    (
        VoiceCommand::Repeat,
        &[
            "nochmal",
            "noch einmal",
            "wiederhole das",
            "bitte wiederholen",
            "wiederholen",
            "sag das nochmal",
            "sag das noch einmal",
            "wie bitte",
        ],
    ),
    (
        VoiceCommand::VolumeUp,
        &[
            "lauter",
            "bitte lauter",
            "mach lauter",
            "mach es lauter",
            "etwas lauter",
            "ein bisschen lauter",
        ],
    ),
    (
        VoiceCommand::VolumeDown,
        &[
            "leiser",
            "bitte leiser",
            "mach leiser",
            "mach es leiser",
            "etwas leiser",
            "ein bisschen leiser",
        ],
    ),
    (
        VoiceCommand::SpeedUp,
        &[
            "schneller",
            "sprich schneller",
            "schneller sprechen",
            "etwas schneller",
        ],
    ),
    (
        VoiceCommand::SpeedDown,
        &[
            "langsamer",
            "sprich langsamer",
            "langsamer sprechen",
            "etwas langsamer",
        ],
    ),
    (
        VoiceCommand::MicOff,
        &[
            "mikrofon aus",
            "hoer nicht mehr zu",
            "zuhoeren beenden",
            "nicht mehr zuhoeren",
        ],
    ),
];

const EN: &[(VoiceCommand, &[&str])] = &[
    (
        VoiceCommand::Stop,
        &[
            "stop",
            "stop it",
            "stop talking",
            "be quiet",
            "quiet",
            "enough",
            "that's enough",
            "thats enough",
            "shut up",
            "sky stop",
            "hold on",
            "wait",
        ],
    ),
    (
        VoiceCommand::Cancel,
        &[
            "cancel",
            "cancel that",
            "never mind",
            "nevermind",
            "forget it",
            "forget that",
            "sky cancel",
        ],
    ),
    (
        VoiceCommand::Repeat,
        &[
            "repeat",
            "repeat that",
            "say that again",
            "say it again",
            "again",
            "once more",
            "come again",
            "pardon",
        ],
    ),
    (
        VoiceCommand::VolumeUp,
        &[
            "louder",
            "speak up",
            "turn it up",
            "volume up",
            "a bit louder",
            "little louder",
        ],
    ),
    (
        VoiceCommand::VolumeDown,
        &[
            "quieter",
            "softer",
            "turn it down",
            "volume down",
            "a bit quieter",
            "little quieter",
        ],
    ),
    (
        VoiceCommand::SpeedUp,
        &["faster", "speak faster", "talk faster", "a bit faster"],
    ),
    (
        VoiceCommand::SpeedDown,
        &[
            "slower",
            "speak slower",
            "talk slower",
            "slow down",
            "a bit slower",
        ],
    ),
    (
        VoiceCommand::MicOff,
        &[
            "microphone off",
            "stop listening",
            "mute microphone",
            "mute the microphone",
        ],
    ),
];

/// Lower-cases, folds umlauts and removes punctuation, so recognizer spelling variants
/// ("Stopp!", "stopp.", "hör auf") compare equal to the tables above.
pub fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'ä' => out.push_str("ae"),
            'ö' => out.push_str("oe"),
            'ü' => out.push_str("ue"),
            'ß' => out.push_str("ss"),
            c if c.is_alphanumeric() || c == '\'' => out.push(c),
            '’' => out.push('\''),
            _ => out.push(' '),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Normalizes `"thats"`-style variants so that "that's" and "thats" match the same entry.
fn loosen(s: &str) -> String {
    s.replace('\'', "")
}

/// Parses an utterance. Returns `None` for anything that is not exactly a known command.
pub fn parse(text: &str, language: &Language) -> Option<VoiceCommand> {
    let n = loosen(&normalize(text));
    if n.is_empty() || n.split(' ').count() > MAX_WORDS {
        return None;
    }
    let tables: Vec<&[(VoiceCommand, &[&str])]> = match language {
        Language::German | Language::GermanAustria => vec![DE],
        Language::English => vec![EN],
        _ => vec![DE, EN],
    };
    for table in tables {
        for (cmd, phrases) in table {
            if phrases.iter().any(|p| loosen(p) == n) {
                return Some(*cmd);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn german_commands_with_punctuation_and_umlauts() {
        let l = Language::German;
        assert_eq!(parse("Stopp!", &l), Some(VoiceCommand::Stop));
        assert_eq!(parse("Hör auf.", &l), Some(VoiceCommand::Stop));
        assert_eq!(parse("Bitte lauter", &l), Some(VoiceCommand::VolumeUp));
        assert_eq!(parse("Leiser.", &l), Some(VoiceCommand::VolumeDown));
        assert_eq!(parse("Wiederhole das", &l), Some(VoiceCommand::Repeat));
        assert_eq!(parse("Mikrofon aus", &l), Some(VoiceCommand::MicOff));
        assert_eq!(
            parse("Jetzt reicht's", &Language::GermanAustria),
            Some(VoiceCommand::Stop)
        );
    }

    #[test]
    fn english_commands() {
        let l = Language::English;
        assert_eq!(parse("Stop.", &l), Some(VoiceCommand::Stop));
        assert_eq!(parse("That's enough!", &l), Some(VoiceCommand::Stop));
        assert_eq!(parse("never mind", &l), Some(VoiceCommand::Cancel));
        assert_eq!(parse("Say that again", &l), Some(VoiceCommand::Repeat));
        assert_eq!(parse("slow down", &l), Some(VoiceCommand::SpeedDown));
    }

    #[test]
    fn longer_sentences_are_not_commands() {
        assert_eq!(
            parse(
                "Bitte stopp die Wiedergabe der Musik jetzt sofort",
                &Language::German
            ),
            None
        );
        assert_eq!(
            parse("What does stop mean in Rust", &Language::English),
            None
        );
        assert_eq!(parse("", &Language::Auto), None);
    }

    #[test]
    fn language_restricts_tables_but_auto_accepts_both() {
        assert_eq!(parse("lauter", &Language::English), None);
        assert_eq!(
            parse("lauter", &Language::Auto),
            Some(VoiceCommand::VolumeUp)
        );
        assert_eq!(
            parse("louder", &Language::Auto),
            Some(VoiceCommand::VolumeUp)
        );
        assert_eq!(parse("Other", &Language::Other("fr".into())), None);
    }

    #[test]
    fn all_table_phrases_parse_to_their_command() {
        for (table, lang) in [(DE, Language::German), (EN, Language::English)] {
            for (cmd, phrases) in table {
                for p in *phrases {
                    assert_eq!(parse(p, &lang), Some(*cmd), "phrase {p:?}");
                }
            }
        }
    }

    #[test]
    fn no_phrase_is_claimed_by_two_commands() {
        for table in [DE, EN] {
            let mut seen = std::collections::HashMap::new();
            for (cmd, phrases) in table {
                for p in *phrases {
                    let prev = seen.insert(loosen(p), *cmd);
                    assert!(prev.is_none() || prev == Some(*cmd), "ambiguous {p:?}");
                }
            }
        }
    }
}
