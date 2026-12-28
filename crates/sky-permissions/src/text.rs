//! Making text that comes from a model or from the screen safe to show in a
//! permission prompt or a log line.

/// Characters that change how text is displayed or hide content: direction
/// marks, zero-width and blank characters, and the ranges that can carry a
/// whole hidden message (variation selectors, the Unicode "tag" block).
/// U+FE0F is left out: it only asks for the coloured form of an emoji.
pub(crate) fn is_invisible_or_bidi(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180B}'..='\u{180F}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{2800}'
            | '\u{3164}'
            | '\u{FE00}'..='\u{FE0E}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF0}'..='\u{FFFB}'
            | '\u{1BCA0}'..='\u{1BCA3}'
            | '\u{1D173}'..='\u{1D17A}'
            | '\u{E0000}'..='\u{E0FFF}'
    )
}

/// Returns `input` made safe for display: control characters and line
/// breaks become spaces, invisible and bidirectional-override characters are
/// dropped, whitespace runs collapse, and the result is cut to `max_chars`
/// characters with an ellipsis.
///
/// A prompt must show what will happen, not what an attacker wants the user
/// to read: a right-to-left override can make `evil.exe` look like `exe.live`.
pub fn sanitize_display(input: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut count = 0usize;
    let mut pending_space = false;
    for c in input.chars() {
        if is_invisible_or_bidi(c) {
            continue;
        }
        if c.is_control() || c.is_whitespace() {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            if count >= max_chars {
                break;
            }
            out.push(' ');
            count += 1;
            pending_space = false;
        }
        if count >= max_chars {
            out.push('…');
            return out;
        }
        out.push(c);
        count += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapses_whitespace_and_controls() {
        assert_eq!(sanitize_display("a\n\n b\t\tc\u{7}d", 50), "a b c d");
        assert_eq!(sanitize_display("  \n ", 50), "");
    }

    #[test]
    fn drops_bidi_and_zero_width_and_tag_characters() {
        let spoof = "report\u{202E}fdp.exe";
        assert_eq!(sanitize_display(spoof, 50), "reportfdp.exe");
        assert_eq!(sanitize_display("a\u{200B}b\u{FEFF}c", 50), "abc");
        assert_eq!(sanitize_display("x\u{E0041}\u{E0042}y", 50), "xy");
    }

    #[test]
    fn truncates_with_an_ellipsis_on_a_character_boundary() {
        assert_eq!(sanitize_display("abcdef", 3), "abc…");
        assert_eq!(sanitize_display("abc", 3), "abc");
        assert_eq!(sanitize_display("äöüß", 2), "äö…");
        assert_eq!(sanitize_display("a b", 1), "a");
    }
}
