//! Turns a streamed chat answer into short, speakable sentences.
//!
//! Text-to-speech should start as soon as the first sentence is complete, not after the whole
//! answer. [`SentenceChunker`] consumes token deltas, strips Markdown, never speaks code blocks
//! and URLs, and avoids splitting after abbreviations and ordinal numbers.

/// Words after which a period does not end a sentence (compared lower-case, without the dot).
const ABBREVIATIONS: &[&str] = &[
    "z.b", "d.h", "u.a", "z.t", "i.d.r", "o.ä", "u.u", "s.o", "s.u", "e.g", "i.e", "dr", "prof",
    "mr", "mrs", "ms", "nr", "usw", "bzw", "ca", "vs", "etc", "evtl", "ggf", "inkl", "max", "min",
    "st", "str", "tel", "vgl", "abb", "bsp", "fa", "hr", "fr",
];

/// Settings for [`SentenceChunker`].
#[derive(Debug, Clone)]
pub struct ChunkerConfig {
    /// Spoken once instead of a fenced code block, e.g. "Code block omitted." Empty = silent.
    pub code_placeholder: String,
    /// Spoken instead of a URL. Empty = silent.
    pub url_placeholder: String,
    /// If the first sentence is still incomplete after this many characters, split at the
    /// last comma or space so speech starts early.
    pub first_chunk_max_chars: usize,
    /// Never emit fragments shorter than this unless the answer ends (avoids "Ok." as a chunk).
    pub min_chunk_chars: usize,
}

impl Default for ChunkerConfig {
    fn default() -> Self {
        Self {
            code_placeholder: "Code block omitted.".into(),
            url_placeholder: "link".into(),
            first_chunk_max_chars: 110,
            min_chunk_chars: 12,
        }
    }
}

/// Streaming sentence splitter. Not `Send`-sensitive; plain data.
#[derive(Debug, Clone)]
pub struct SentenceChunker {
    cfg: ChunkerConfig,
    text: String,
    held_ticks: String,
    in_code: bool,
    emitted_any: bool,
}

impl SentenceChunker {
    /// Creates a chunker.
    pub fn new(cfg: ChunkerConfig) -> Self {
        Self {
            cfg,
            text: String::new(),
            held_ticks: String::new(),
            in_code: false,
            emitted_any: false,
        }
    }

    /// Adds a streamed delta and returns the sentences that became complete.
    pub fn push(&mut self, delta: &str) -> Vec<String> {
        let mut input = std::mem::take(&mut self.held_ticks);
        input.push_str(delta);
        // A fence may be split across deltas: hold back trailing backticks.
        let trailing = input.chars().rev().take_while(|c| *c == '`').count();
        if trailing > 0 && trailing < 3 {
            let cut = input.len() - trailing;
            self.held_ticks = input[cut..].to_string();
            input.truncate(cut);
        }
        let mut rest = input.as_str();
        while let Some(pos) = rest.find("```") {
            let (before, after) = rest.split_at(pos);
            if !self.in_code {
                self.text.push_str(before);
            }
            if self.in_code {
                self.in_code = false;
            } else {
                self.in_code = true;
                self.text.push('\n');
                self.text.push_str("\u{1}CODE\u{1}");
                self.text.push('\n');
            }
            rest = &after[3..];
        }
        if !self.in_code {
            self.text.push_str(rest);
        }
        self.drain_complete()
    }

    /// Flushes whatever is left (call when the answer is complete).
    pub fn finish(&mut self) -> Vec<String> {
        self.text.push_str(&std::mem::take(&mut self.held_ticks));
        let mut out = self.drain_complete();
        let tail = std::mem::take(&mut self.text);
        if let Some(s) = self.clean(&tail) {
            out.push(s);
        }
        self.in_code = false;
        self.emitted_any = false;
        out
    }

    /// Discards buffered text (the user interrupted).
    pub fn reset(&mut self) {
        self.text.clear();
        self.held_ticks.clear();
        self.in_code = false;
        self.emitted_any = false;
    }

    fn drain_complete(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        while let Some(cut) = self.find_boundary() {
            let sentence: String = self.text.drain(..cut).collect();
            if let Some(s) = self.clean(&sentence) {
                out.push(s);
                self.emitted_any = true;
            }
        }
        if !self.emitted_any && self.text.chars().count() > self.cfg.first_chunk_max_chars {
            if let Some(cut) = self.early_cut() {
                let sentence: String = self.text.drain(..cut).collect();
                if let Some(s) = self.clean(&sentence) {
                    out.push(s);
                    self.emitted_any = true;
                }
            }
        }
        out
    }

    /// Byte index just after the first complete sentence in the buffer.
    fn find_boundary(&self) -> Option<usize> {
        let t = &self.text;
        let chars: Vec<(usize, char)> = t.char_indices().collect();
        for (i, &(idx, c)) in chars.iter().enumerate() {
            let end = idx + c.len_utf8();
            let next = chars.get(i + 1).map(|&(_, n)| n);
            let boundary = match c {
                '\n' => true,
                '!' | '?' | '…' => next.is_some_and(char::is_whitespace),
                '.' => match next {
                    Some(n) if n.is_whitespace() => !self.is_abbrev_or_ordinal(&t[..idx]),
                    _ => false,
                },
                ':' => next == Some('\n'),
                _ => false,
            };
            if boundary && self.long_enough(&t[..end]) {
                // Include one trailing whitespace char so the remainder starts clean.
                return Some(end);
            }
        }
        None
    }

    fn long_enough(&self, s: &str) -> bool {
        s.trim().chars().count() >= self.cfg.min_chunk_chars || s.ends_with('\n')
    }

    fn is_abbrev_or_ordinal(&self, before: &str) -> bool {
        let word: String = before
            .chars()
            .rev()
            .take_while(|c| !c.is_whitespace())
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        let w = word
            .trim_matches(|c: char| !c.is_alphanumeric() && c != '.')
            .to_lowercase();
        if ABBREVIATIONS.contains(&w.as_str()) {
            return true;
        }
        // "3." / "am 3. Mai": a number followed by a period never ends a sentence on its own;
        // the tail is flushed by `finish`. Single letters ("z. B.", "J. Smith") likewise.
        (!w.is_empty() && w.chars().all(|c| c.is_ascii_digit()))
            || (w.chars().count() == 1 && w.chars().all(char::is_alphabetic))
    }

    fn early_cut(&self) -> Option<usize> {
        let limit = self
            .text
            .char_indices()
            .nth(self.cfg.first_chunk_max_chars)
            .map(|(i, _)| i)
            .unwrap_or(self.text.len());
        let head = &self.text[..limit];
        let min = self.cfg.min_chunk_chars.max(30);
        let by = |pat: char| {
            head.rfind(pat)
                .filter(|&i| head[..i].chars().count() >= min)
        };
        by(',').or_else(|| by(' ')).map(|i| i + 1)
    }

    /// Strips Markdown and replaces code and URLs. `None` if nothing speakable remains.
    fn clean(&self, raw: &str) -> Option<String> {
        let mut out = String::new();
        let mut code_marker = false;
        for line in raw.lines() {
            if line.contains("\u{1}CODE\u{1}") {
                code_marker = true;
                continue;
            }
            let l = line.trim();
            let l = l.trim_start_matches('#').trim_start();
            let l = l
                .strip_prefix("- ")
                .or_else(|| l.strip_prefix("* "))
                .or_else(|| l.strip_prefix("> "))
                .unwrap_or(l);
            let l = strip_inline(l, &self.cfg.url_placeholder);
            let l = l.trim();
            if l.is_empty()
                || l.chars()
                    .all(|c| matches!(c, '-' | '|' | ':' | '=' | '_' | ' '))
            {
                continue;
            }
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&l.replace('|', ", "));
        }
        if code_marker && !self.cfg.code_placeholder.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(&self.cfg.code_placeholder);
        }
        let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
        if out.chars().any(char::is_alphanumeric) {
            Some(out)
        } else {
            None
        }
    }
}

/// Removes emphasis markers, inline-code backticks, link syntax and emoji; replaces bare URLs.
fn strip_inline(line: &str, url_placeholder: &str) -> String {
    let mut s = String::with_capacity(line.len());
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // [text](url) -> text
        if c == '[' {
            if let Some(close) = chars[i..].iter().position(|&x| x == ']') {
                let j = i + close;
                if chars.get(j + 1) == Some(&'(') {
                    if let Some(p) = chars[j..].iter().position(|&x| x == ')') {
                        s.extend(&chars[i + 1..j]);
                        i = j + p + 1;
                        continue;
                    }
                }
            }
        }
        if matches!(c, '*' | '_' | '`' | '~') {
            // keep underscores inside words (snake_case)
            let inside_word = c == '_'
                && i > 0
                && chars[i - 1].is_alphanumeric()
                && chars.get(i + 1).is_some_and(|n| n.is_alphanumeric());
            if !inside_word {
                i += 1;
                continue;
            }
        }
        if is_emoji(c) {
            i += 1;
            continue;
        }
        s.push(c);
        i += 1;
    }
    // Bare URLs.
    s.split(' ')
        .map(|w| {
            if w.starts_with("http://") || w.starts_with("https://") || w.starts_with("www.") {
                let trail: String = w
                    .chars()
                    .rev()
                    .take_while(|c| matches!(c, '.' | ',' | ';' | ')' | '!' | '?'))
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect();
                format!("{url_placeholder}{trail}")
            } else {
                w.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_emoji(c: char) -> bool {
    matches!(c as u32, 0x1F300..=0x1FAFF | 0x2600..=0x27BF | 0xFE0F | 0x200D)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(chunks: &[&str]) -> Vec<String> {
        let mut c = SentenceChunker::new(ChunkerConfig::default());
        let mut out = Vec::new();
        for d in chunks {
            out.extend(c.push(d));
        }
        out.extend(c.finish());
        out
    }

    #[test]
    fn splits_on_sentence_ends_across_deltas() {
        let out = run(&[
            "Hallo Welt",
            ", wie geht ",
            "es dir? Mir geht",
            "'s gut. Danke!",
        ]);
        assert_eq!(
            out,
            vec!["Hallo Welt, wie geht es dir?", "Mir geht's gut.", "Danke!"]
        );
    }

    #[test]
    fn abbreviations_and_ordinals_do_not_split() {
        let out = run(&["Das gilt z. B. für Dr. Müller am 3. Mai. Ende des Satzes."]);
        assert_eq!(out.len(), 2, "{out:?}");
        assert!(out[0].ends_with("Mai."), "{out:?}");
        let out = run(&["Pi is 3.14159 roughly. Next sentence here."]);
        assert_eq!(out, vec!["Pi is 3.14159 roughly.", "Next sentence here."]);
    }

    #[test]
    fn code_blocks_are_replaced_by_placeholder_even_when_fence_is_split() {
        let out = run(&[
            "Here is code:\n``",
            "`rust\nfn main() { println!(\"hi.\"); }\n``",
            "`\nThat was it. Bye now!",
        ]);
        let joined = out.join(" | ");
        assert!(!joined.contains("println"), "{joined}");
        assert!(joined.contains("Code block omitted."), "{joined}");
        assert!(joined.contains("Bye now!"), "{joined}");
    }

    #[test]
    fn markdown_is_stripped() {
        let out = run(&[
            "## Titel\n- **fett** und _kursiv_ mit `code` und [Link](https://example.com/x)\n",
        ]);
        assert_eq!(out, vec!["Titel", "fett und kursiv mit code und Link"]);
    }

    #[test]
    fn urls_are_not_read_aloud() {
        let out = run(&["Siehe https://example.com/pfad?x=1 für Details. Okay."]);
        assert!(out[0].contains("link"), "{out:?}");
        assert!(!out[0].contains("example"), "{out:?}");
    }

    #[test]
    fn long_first_sentence_is_split_early() {
        let long = "Dies ist ein ziemlich langer erster Satz, der kein Satzende hat und deshalb früh geteilt werden soll damit die Sprachausgabe schnell beginnen kann und weiter geht es";
        let mut c = SentenceChunker::new(ChunkerConfig::default());
        let out = c.push(long);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].ends_with(','), "{out:?}");
        let rest = c.finish();
        assert_eq!(rest.len(), 1);
    }

    #[test]
    fn short_fragments_are_merged_into_next_sentence() {
        let out = run(&["Ok. Das ist die eigentliche Antwort auf die Frage."]);
        assert_eq!(
            out,
            vec!["Ok. Das ist die eigentliche Antwort auf die Frage."]
        );
    }

    #[test]
    fn empty_and_symbol_only_input_gives_nothing() {
        assert!(run(&["", "   ", "---\n***\n"]).is_empty());
        assert!(run(&["😀🎉"]).is_empty());
    }

    #[test]
    fn reset_discards_state() {
        let mut c = SentenceChunker::new(ChunkerConfig::default());
        c.push("```code without end");
        c.reset();
        assert_eq!(c.push("Neuer Satz hier. "), vec!["Neuer Satz hier."]);
    }
}
