//! Platform-neutral keys and key chords.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// A modifier key. `Meta` is the Windows key on Windows, Command on macOS
/// and Super on Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Modifier {
    Control,
    Shift,
    Alt,
    Meta,
}

/// A non-modifier key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "kind", content = "value")]
pub enum Key {
    /// A key that produces this character without modifiers on a US layout
    /// (letters are lower case: `Char('a')`). Backends map it through the
    /// active keyboard layout.
    Char(char),
    Enter,
    Tab,
    Escape,
    Backspace,
    Delete,
    Insert,
    Space,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// Function keys F1 to F24.
    F(u8),
}

/// A key with modifiers, such as `ctrl+shift+t`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyChord {
    /// Sorted and without duplicates.
    pub modifiers: Vec<Modifier>,
    pub key: Key,
}

/// Why a chord string could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid key chord {input:?}: {reason}")]
pub struct KeyParseError {
    pub input: String,
    pub reason: &'static str,
}

impl KeyChord {
    pub fn new(modifiers: impl IntoIterator<Item = Modifier>, key: Key) -> Self {
        let mut modifiers: Vec<Modifier> = modifiers.into_iter().collect();
        modifiers.sort();
        modifiers.dedup();
        Self { modifiers, key }
    }

    pub fn has(&self, m: Modifier) -> bool {
        self.modifiers.contains(&m)
    }
}

impl FromStr for KeyChord {
    type Err = KeyParseError;

    /// Parses `"ctrl+shift+t"`, `"Meta+Space"`, `"enter"`, `"f5"`, `"+"`.
    /// Names are case-insensitive. `cmd`, `command`, `super`, `win` and
    /// `windows` mean [`Modifier::Meta`]; `option` means `Alt`.
    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let err = |reason| KeyParseError {
            input: input.to_string(),
            reason,
        };
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err(err("empty"));
        }
        if trimmed.len() > 64 {
            return Err(err("too long"));
        }
        // A trailing "+" names the plus key itself ("ctrl++").
        let (head, last) = if let Some(prefix) = trimmed.strip_suffix("++") {
            (prefix, "+")
        } else if trimmed == "+" {
            ("", "+")
        } else {
            match trimmed.rsplit_once('+') {
                Some((h, l)) => (h, l),
                None => ("", trimmed),
            }
        };
        let mut modifiers = Vec::new();
        if !head.is_empty() {
            for part in head.split('+') {
                let m = parse_modifier(part.trim()).ok_or_else(|| err("unknown modifier"))?;
                modifiers.push(m);
            }
        }
        let key = parse_key(last.trim()).ok_or_else(|| err("unknown key"))?;
        Ok(KeyChord::new(modifiers, key))
    }
}

fn parse_modifier(s: &str) -> Option<Modifier> {
    Some(match s.to_ascii_lowercase().as_str() {
        "ctrl" | "control" => Modifier::Control,
        "shift" => Modifier::Shift,
        "alt" | "option" | "opt" => Modifier::Alt,
        "meta" | "cmd" | "command" | "super" | "win" | "windows" => Modifier::Meta,
        _ => return None,
    })
}

fn parse_key(s: &str) -> Option<Key> {
    let mut chars = s.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        if c.is_control() {
            return None;
        }
        return Some(if c == ' ' {
            Key::Space
        } else {
            Key::Char(c.to_lowercase().next().unwrap_or(c))
        });
    }
    let lower = s.to_ascii_lowercase();
    Some(match lower.as_str() {
        "enter" | "return" => Key::Enter,
        "tab" => Key::Tab,
        "esc" | "escape" => Key::Escape,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "insert" | "ins" => Key::Insert,
        "space" => Key::Space,
        "up" | "arrowup" => Key::Up,
        "down" | "arrowdown" => Key::Down,
        "left" | "arrowleft" => Key::Left,
        "right" | "arrowright" => Key::Right,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "plus" => Key::Char('+'),
        _ => {
            let n: u8 = lower.strip_prefix('f')?.parse().ok()?;
            if (1..=24).contains(&n) {
                Key::F(n)
            } else {
                return None;
            }
        }
    })
}

impl fmt::Display for Modifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Modifier::Control => "Ctrl",
            Modifier::Shift => "Shift",
            Modifier::Alt => "Alt",
            Modifier::Meta => "Meta",
        })
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Char(c) => write!(f, "{}", c.to_uppercase()),
            Key::F(n) => write!(f, "F{n}"),
            other => write!(f, "{other:?}"),
        }
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for m in &self.modifiers {
            write!(f, "{m}+")?;
        }
        write!(f, "{}", self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_chords() {
        let c: KeyChord = "ctrl+shift+T".parse().unwrap();
        assert_eq!(c.modifiers, vec![Modifier::Control, Modifier::Shift]);
        assert_eq!(c.key, Key::Char('t'));
        assert_eq!(
            "Cmd+Space".parse::<KeyChord>().unwrap().modifiers,
            vec![Modifier::Meta]
        );
        assert_eq!("enter".parse::<KeyChord>().unwrap().key, Key::Enter);
        assert_eq!("F12".parse::<KeyChord>().unwrap().key, Key::F(12));
        assert_eq!("ctrl++".parse::<KeyChord>().unwrap().key, Key::Char('+'));
        assert_eq!("+".parse::<KeyChord>().unwrap().key, Key::Char('+'));
        assert_eq!(
            "shift+ctrl+shift+a".parse::<KeyChord>().unwrap().modifiers,
            vec![Modifier::Control, Modifier::Shift]
        );
    }

    #[test]
    fn rejects_bad_chords() {
        for bad in [
            "",
            "ctrl+",
            "hyper+a",
            "f25",
            "f0",
            "ctrl+nosuchkey",
            "\u{7}",
        ] {
            assert!(bad.parse::<KeyChord>().is_err(), "{bad:?} should fail");
        }
        assert!("a".repeat(100).parse::<KeyChord>().is_err());
    }

    #[test]
    fn display_round_trip() {
        let c: KeyChord = "alt+f4".parse().unwrap();
        assert_eq!(c.to_string(), "Alt+F4");
        let again: KeyChord = c.to_string().parse().unwrap();
        assert_eq!(again, c);
    }
}
