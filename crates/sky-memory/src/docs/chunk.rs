//! Splitting extracted text into chunks of a size that suits retrieval.

pub(crate) const CHUNK_CHARS: usize = 1_200;
const OVERLAP_CHARS: usize = 150;
const OVERLAP_LINES: usize = 3;

/// A piece of a document with a human-readable location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    pub loc: String,
    pub text: String,
}

fn char_len(s: &str) -> usize {
    s.chars().count()
}

/// Largest index `<= max_chars` characters into `s` that ends on whitespace
/// (or the hard limit when there is none), as a byte offset.
fn cut_point(s: &str, max_chars: usize) -> usize {
    let mut last_space = None;
    let mut end = s.len();
    for (n, (i, c)) in s.char_indices().enumerate() {
        if n == max_chars {
            end = i;
            break;
        }
        if c.is_whitespace() && n > max_chars / 2 {
            last_space = Some(i);
        }
    }
    if end == s.len() {
        return end;
    }
    last_space.unwrap_or(end)
}

/// Prose: paragraphs are packed into chunks of about [`CHUNK_CHARS`]; a
/// paragraph longer than that is cut at whitespace. Consecutive chunks of the
/// same text overlap slightly so a sentence on the boundary is found in both.
pub(crate) fn split_prose(loc: &str, text: &str) -> Vec<Section> {
    let mut chunks: Vec<String> = Vec::new();
    let mut cur = String::new();
    let push = |cur: &mut String, chunks: &mut Vec<String>| {
        if !cur.trim().is_empty() {
            chunks.push(cur.trim().to_string());
        }
        cur.clear();
    };
    for para in text.split("\n\n") {
        let para = para.trim();
        if para.is_empty() {
            continue;
        }
        let mut rest = para;
        while char_len(rest) > CHUNK_CHARS {
            if !cur.is_empty() {
                push(&mut cur, &mut chunks);
            }
            let cut = cut_point(rest, CHUNK_CHARS);
            chunks.push(rest[..cut].trim().to_string());
            rest = rest[cut..].trim_start();
        }
        if char_len(&cur) + char_len(rest) + 2 > CHUNK_CHARS && !cur.is_empty() {
            push(&mut cur, &mut chunks);
        }
        if !cur.is_empty() {
            cur.push_str("\n\n");
        }
        cur.push_str(rest);
    }
    push(&mut cur, &mut chunks);
    // Overlap: prefix each chunk with the tail of the previous one.
    let mut out = Vec::with_capacity(chunks.len());
    for (i, c) in chunks.iter().enumerate() {
        let text = if i > 0 {
            let prev = &chunks[i - 1];
            let skip = char_len(prev).saturating_sub(OVERLAP_CHARS);
            let start = prev.char_indices().nth(skip).map_or(0, |(b, _)| b);
            let tail = &prev[start..];
            // Begin at a word boundary.
            let tail = tail
                .find(char::is_whitespace)
                .map_or(tail, |p| tail[p..].trim_start());
            format!("{tail} {c}")
        } else {
            c.clone()
        };
        out.push(Section {
            loc: loc.to_string(),
            text,
        });
    }
    out
}

/// Source code and other line-oriented text: groups lines into chunks of
/// about [`CHUNK_CHARS`], preferring to break at blank lines, with
/// [`OVERLAP_LINES`] lines of overlap. `loc` is `lines a-b`.
pub(crate) fn split_lines(text: &str) -> Vec<Section> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut start = 0usize;
    while start < lines.len() {
        let mut end = start;
        let mut size = 0usize;
        let mut last_blank = None;
        while end < lines.len() {
            let len = char_len(lines[end]) + 1;
            if size + len > CHUNK_CHARS && end > start {
                break;
            }
            size += len;
            if lines[end].trim().is_empty() {
                last_blank = Some(end);
            }
            end += 1;
        }
        if end < lines.len() {
            if let Some(b) = last_blank {
                if b > start + 2 {
                    end = b + 1;
                }
            }
        }
        // A single huge line (minified code) is cut by characters.
        if end == start + 1 && char_len(lines[start]) > CHUNK_CHARS {
            let mut rest = lines[start];
            while !rest.is_empty() {
                let cut = cut_point(rest, CHUNK_CHARS);
                out.push(Section {
                    loc: format!("line {}", start + 1),
                    text: rest[..cut].to_string(),
                });
                rest = &rest[cut..];
            }
        } else {
            let body = lines[start..end].join("\n");
            if !body.trim().is_empty() {
                out.push(Section {
                    loc: format!("lines {}-{}", start + 1, end),
                    text: body,
                });
            }
        }
        if end >= lines.len() {
            break;
        }
        start = end.saturating_sub(OVERLAP_LINES).max(start + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_text_is_one_chunk() {
        let s = split_prose("page 1", "Hello world.\n\nSecond paragraph.");
        assert_eq!(s.len(), 1);
        assert!(s[0].text.contains("Second paragraph"));
        assert_eq!(s[0].loc, "page 1");
    }

    #[test]
    fn long_text_is_split_with_bounded_chunks_and_overlap() {
        let para = "word ".repeat(200);
        let text = format!("{para}\n\n{para}\n\n{para}");
        let s = split_prose("", &text);
        assert!(s.len() >= 3);
        for c in &s {
            assert!(
                char_len(&c.text) <= CHUNK_CHARS + OVERLAP_CHARS + 10,
                "{}",
                char_len(&c.text)
            );
        }
        assert!(!s.iter().any(|c| c.text.trim().is_empty()));
    }

    #[test]
    fn a_giant_unbroken_word_is_still_cut() {
        let s = split_prose("", &"x".repeat(5000));
        assert!(s.len() >= 4);
    }

    #[test]
    fn code_is_split_by_lines_with_locations() {
        let code: String = (0..300)
            .map(|i| format!("let value_{i} = compute({i});\n"))
            .collect();
        let s = split_lines(&code);
        assert!(s.len() > 3);
        assert_eq!(s[0].loc, "lines 1-".to_string() + &s[0].loc[8..]);
        // Chunks overlap: the second starts before the first ends.
        let end_first: usize = s[0].loc[8..].parse().unwrap();
        let start_second: usize = s[1].loc[6..].split('-').next().unwrap().parse().unwrap();
        assert!(start_second <= end_first);
        // Every line appears in at least one chunk.
        let joined: String = s
            .iter()
            .map(|c| c.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(joined.contains("value_0 ") && joined.contains("value_299 "));
    }

    #[test]
    fn minified_single_line_is_cut() {
        let s = split_lines(&"a;".repeat(5000));
        assert!(s.len() >= 8);
    }

    #[test]
    fn multibyte_text_is_cut_on_char_boundaries() {
        let s = split_prose("", &"日本語のテキスト ".repeat(600));
        assert!(s.len() > 1);
    }
}
