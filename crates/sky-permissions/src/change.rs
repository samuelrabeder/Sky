//! What a write would do to a text file, for the question that comes first.
//!
//! The user decides by reading this, so it must not hide anything: characters
//! that are invisible or reorder text are shown by their number, and whatever
//! does not fit is counted and reported as missing.

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use serde::Serialize;
use similar::{Algorithm, ChangeTag, TextDiff};

use crate::text::is_invisible_or_bidi;

/// Unchanged lines around each change.
const CONTEXT_LINES: usize = 3;
/// Most lines sent to the window; the rest is only counted.
const MAX_LINES: usize = 4000;
/// Longer lines are cut.
const MAX_LINE_CHARS: usize = 1000;
/// After this the comparison stops looking for the shortest result. The
/// result stays correct, only longer.
const DIFF_TIME: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ChangeKind {
    Create,
    Modify,
}

/// The difference between a file and what would replace it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileChange {
    pub kind: ChangeKind,
    /// Lines added and removed in the whole file, also those not in `hunks`.
    pub added: usize,
    pub removed: usize,
    pub hunks: Vec<Hunk>,
    /// Lines were left out or cut.
    pub truncated: bool,
    /// The kinds of line ending in the file change. They are not visible in
    /// the lines; a mixed file that stays mixed is not reported.
    pub line_endings: bool,
}

/// Neighbouring changes with the lines around them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hunk {
    /// Number of the first line before and after the change, from 1.
    pub old_start: usize,
    pub new_start: usize,
    pub lines: Vec<Line>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum LineKind {
    Context,
    Add,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Line {
    pub kind: LineKind,
    /// Without its line ending; see [`visible`].
    pub text: String,
    /// The last line of the file, without a line break after it.
    pub no_newline: bool,
}

impl FileChange {
    /// Compares the content on disk (`None` for a new file) with `new`.
    pub fn between(old: Option<&str>, new: &str) -> Self {
        let kind = match old {
            Some(_) => ChangeKind::Modify,
            None => ChangeKind::Create,
        };
        let old = old.unwrap_or_default();
        let diff = TextDiff::configure()
            .algorithm(Algorithm::Patience)
            .deadline(Instant::now() + DIFF_TIME)
            .diff_lines(old, new);

        let mut change = Self {
            kind,
            added: 0,
            removed: 0,
            hunks: Vec::new(),
            truncated: false,
            line_endings: match (endings(old), endings(new)) {
                // Without a line break there is nothing to change.
                ([false, false, false], _) | (_, [false, false, false]) => false,
                (before, after) => before != after,
            },
        };
        let mut shown = 0;
        for group in diff.grouped_ops(CONTEXT_LINES) {
            let Some(first) = group.first() else { continue };
            let mut hunk = Hunk {
                old_start: first.old_range().start + 1,
                new_start: first.new_range().start + 1,
                lines: Vec::new(),
            };
            for line in group.iter().flat_map(|op| diff.iter_changes(op)) {
                let kind = match line.tag() {
                    ChangeTag::Equal => LineKind::Context,
                    ChangeTag::Insert => LineKind::Add,
                    ChangeTag::Delete => LineKind::Remove,
                };
                match kind {
                    LineKind::Add => change.added += 1,
                    LineKind::Remove => change.removed += 1,
                    LineKind::Context => {}
                }
                if shown == MAX_LINES {
                    change.truncated = true;
                    continue;
                }
                shown += 1;
                let (text, cut) = visible(without_ending(line.value()));
                change.truncated |= cut;
                hunk.lines.push(Line {
                    kind,
                    text,
                    no_newline: line.missing_newline(),
                });
            }
            if !hunk.lines.is_empty() {
                change.hunks.push(hunk);
            }
        }
        change
    }
}

/// Whether a text has `\n`, `\r\n` and lone `\r` line ends.
fn endings(text: &str) -> [bool; 3] {
    let bytes = text.as_bytes();
    let mut found = [false; 3];
    for (i, b) in bytes.iter().enumerate() {
        match b {
            b'\n' if i > 0 && bytes[i - 1] == b'\r' => found[1] = true,
            b'\n' => found[0] = true,
            b'\r' if bytes.get(i + 1) != Some(&b'\n') => found[2] = true,
            _ => {}
        }
    }
    found
}

fn without_ending(line: &str) -> &str {
    line.strip_suffix("\r\n")
        .or_else(|| line.strip_suffix(['\n', '\r']))
        .unwrap_or(line)
}

/// `line` with every character shown that an editor would hide, such as
/// `‹U+202E›`. Tabs stay. Returns whether the line was cut.
fn visible(line: &str) -> (String, bool) {
    let mut out = String::with_capacity(line.len().min(MAX_LINE_CHARS * 4));
    for (i, c) in line.chars().enumerate() {
        if i == MAX_LINE_CHARS {
            return (out, true);
        }
        let hidden = c != '\t' && (c.is_control() || is_invisible_or_bidi(c))
            // Spaces that are no spaces to a compiler, and line separators.
            || (c != ' ' && c.is_whitespace() && c != '\t');
        if hidden {
            let _ = write!(out, "‹U+{:04X}›", c as u32);
        } else {
            out.push(c);
        }
    }
    (out, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(change: &FileChange) -> Vec<(LineKind, &str)> {
        change
            .hunks
            .iter()
            .flat_map(|h| h.lines.iter().map(|l| (l.kind, l.text.as_str())))
            .collect()
    }

    #[test]
    fn a_new_file_is_all_added() {
        let change = FileChange::between(None, "a\nb\n");
        assert_eq!(change.kind, ChangeKind::Create);
        assert_eq!((change.added, change.removed), (2, 0));
        assert_eq!(lines(&change), [(LineKind::Add, "a"), (LineKind::Add, "b")]);
        assert!(!change.truncated && !change.line_endings);
    }

    #[test]
    fn distant_changes_get_their_own_hunks_with_line_numbers() {
        let old: String = (1..=30).map(|n| format!("{n}\n")).collect();
        let new = old.replace("\n5\n", "\nfive\n").replace("\n25\n", "\n");
        let change = FileChange::between(Some(&old), &new);
        assert_eq!((change.added, change.removed), (1, 2));
        assert_eq!(change.hunks.len(), 2);
        assert_eq!(
            (change.hunks[0].old_start, change.hunks[0].new_start),
            (2, 2)
        );
        assert_eq!(
            (change.hunks[1].old_start, change.hunks[1].new_start),
            (22, 22)
        );
        assert_eq!(change.hunks[0].lines[3].text, "5");
        assert_eq!(change.hunks[0].lines[4].text, "five");
        // Three lines around each change.
        assert_eq!(change.hunks[0].lines.len(), 8);
        assert_eq!(change.hunks[1].lines.len(), 7);
    }

    #[test]
    fn the_same_content_has_no_hunks() {
        let change = FileChange::between(Some("a\n"), "a\n");
        assert_eq!((change.added, change.removed), (0, 0));
        assert!(change.hunks.is_empty());
    }

    #[test]
    fn hidden_characters_are_shown() {
        let change = FileChange::between(None, "if a\u{202E}b\u{200B} {\u{A0}\tx\u{7}\u{2028}\n");
        assert_eq!(
            lines(&change)[0].1,
            "if a‹U+202E›b‹U+200B› {‹U+00A0›\tx‹U+0007›‹U+2028›"
        );
        // Blank letters, a soft hyphen, an Arabic direction mark and a
        // variation selector, each of which draws nothing.
        assert_eq!(
            visible("a\u{3164}\u{AD}\u{61C}\u{E0101}b").0,
            "a‹U+3164›‹U+00AD›‹U+061C›‹U+E0101›b"
        );
        // Umlauts, other scripts and emoji stay as they are.
        assert_eq!(visible("❤\u{FE0F}").0, "❤\u{FE0F}");
        assert_eq!(visible("äß 日本 🙂").0, "äß 日本 🙂");
    }

    #[test]
    fn changes_no_line_shows_are_named() {
        let change = FileChange::between(Some("a\r\nb\r\n"), "a\nb\n");
        assert!(change.line_endings);
        assert_eq!((change.added, change.removed), (2, 2));

        let change = FileChange::between(Some("a\n"), "a");
        let last = change.hunks[0].lines.last().unwrap();
        assert!(last.no_newline && last.kind == LineKind::Add);
        assert!(!change.hunks[0].lines[0].no_newline);
    }

    #[test]
    fn what_does_not_fit_is_counted_and_reported() {
        let long = "x".repeat(MAX_LINE_CHARS + 1);
        let change = FileChange::between(None, &long);
        assert!(change.truncated);
        assert_eq!(lines(&change)[0].1.len(), MAX_LINE_CHARS);

        let many = "y\n".repeat(MAX_LINES + 10);
        let change = FileChange::between(None, &many);
        assert!(change.truncated);
        assert_eq!(change.added, MAX_LINES + 10);
        assert_eq!(lines(&change).len(), MAX_LINES);
    }

    #[test]
    fn unrelated_big_files_finish_in_time() {
        let text = |seed: u64| {
            let mut n = seed;
            (0..40_000)
                .map(|_| {
                    n = n.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                    format!("{}\n", n >> 50)
                })
                .collect::<String>()
        };
        let started = Instant::now();
        let change = FileChange::between(Some(&text(1)), &text(2));
        assert!(change.truncated && change.added > 0);
        assert!(started.elapsed() < Duration::from_secs(20));
    }
}
