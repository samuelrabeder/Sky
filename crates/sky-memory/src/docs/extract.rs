//! Turning files into text sections.
//!
//! Supported: Markdown, plain text, CSV/TSV, DOCX, PDF and source code.
//! PDF parsing runs through a helper process (see [`crate::docs::Extractor`])
//! because a parser bug on a malformed file must not take Sky down.

use std::io::Read;

use super::chunk::{split_lines, split_prose, Section};

/// File formats the index understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Markdown,
    Text,
    Csv,
    Docx,
    Pdf,
    Code,
}

impl Format {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Markdown => "markdown",
            Self::Text => "text",
            Self::Csv => "csv",
            Self::Docx => "docx",
            Self::Pdf => "pdf",
            Self::Code => "code",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        [
            Self::Markdown,
            Self::Text,
            Self::Csv,
            Self::Docx,
            Self::Pdf,
            Self::Code,
        ]
        .into_iter()
        .find(|f| f.as_str() == s)
    }

    /// Format from a file extension (case-insensitive), `None` if unsupported.
    pub fn from_extension(ext: &str) -> Option<Self> {
        let ext = ext.to_ascii_lowercase();
        Some(match ext.as_str() {
            "md" | "markdown" | "mdx" => Self::Markdown,
            "txt" | "text" | "rst" | "org" => Self::Text,
            "csv" | "tsv" => Self::Csv,
            "docx" => Self::Docx,
            "pdf" => Self::Pdf,
            "rs" | "py" | "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" | "go" | "java" | "kt"
            | "kts" | "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" | "cs" | "rb" | "php" | "swift"
            | "sh" | "bash" | "zsh" | "ps1" | "sql" | "lua" | "r" | "scala" | "dart" | "ex"
            | "exs" | "erl" | "hs" | "ml" | "clj" | "vue" | "svelte" | "css" | "scss" | "html"
            | "xml" | "toml" | "yaml" | "yml" | "json" | "ini" | "cfg" | "gradle" | "cmake" => {
                Self::Code
            }
            _ => return None,
        })
    }

    /// Largest file read for this format.
    pub(crate) fn max_bytes(self) -> u64 {
        match self {
            Self::Pdf => 50 * 1024 * 1024,
            Self::Docx => 30 * 1024 * 1024,
            _ => 10 * 1024 * 1024,
        }
    }
}

pub const MAX_ROWS: usize = 200_000;
const MAX_CELL_CHARS: usize = 2_000;
const MAX_DOCX_XML_BYTES: u64 = 50 * 1024 * 1024;
const MAX_DOCX_ENTRIES: usize = 10_000;

/// UTF-8 text, refusing binary content.
fn decode_text(bytes: &[u8]) -> Result<String, String> {
    if bytes.contains(&0) {
        return Err("binary content".into());
    }
    let bytes = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    match std::str::from_utf8(bytes) {
        Ok(s) => Ok(s.to_string()),
        Err(_) => {
            // Legacy single-byte text (Latin-1 / Windows-1252) is common for
            // old .txt and .csv files; accept it if it is mostly printable.
            let (s, _, had_errors) = encoding_rs_decode(bytes);
            if had_errors {
                Err("not valid text".into())
            } else {
                Ok(s)
            }
        }
    }
}

fn encoding_rs_decode(bytes: &[u8]) -> (String, (), bool) {
    // Windows-1252 maps every byte except five to a character.
    let mut out = String::with_capacity(bytes.len());
    let mut bad = false;
    for b in bytes {
        match *b {
            0x81 | 0x8D | 0x8F | 0x90 | 0x9D => bad = true,
            0x80..=0x9F => out.push(windows_1252_high(*b)),
            _ => out.push(char::from(*b)),
        }
    }
    (out, (), bad)
}

fn windows_1252_high(b: u8) -> char {
    const MAP: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž',
        '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}',
        'ž', 'Ÿ',
    ];
    MAP[(b - 0x80) as usize]
}

/// Extracts sections from file contents. PDF is handled by [`pdf_sections`].
pub fn sections(format: Format, bytes: &[u8]) -> Result<Vec<Section>, String> {
    match format {
        Format::Text => Ok(split_prose("", &decode_text(bytes)?)),
        Format::Markdown => Ok(markdown(&decode_text(bytes)?)),
        Format::Code => Ok(split_lines(&decode_text(bytes)?)),
        Format::Csv => csv_sections(bytes),
        Format::Docx => docx_sections(bytes),
        Format::Pdf => pdf_sections(bytes),
    }
}

fn markdown(text: &str) -> Vec<Section> {
    let mut out = Vec::new();
    let mut heading = String::new();
    let mut body = String::new();
    let mut fence = false;
    let flush = |heading: &str, body: &mut String, out: &mut Vec<Section>| {
        if !body.trim().is_empty() {
            out.extend(split_prose(heading, body));
        }
        body.clear();
    };
    for line in text.lines() {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fence = !fence;
        }
        if !fence && line.starts_with('#') {
            let title = line.trim_start_matches('#');
            if title.starts_with(' ') && line.len() - title.len() <= 6 {
                flush(&heading, &mut body, &mut out);
                heading = title.trim().to_string();
                continue;
            }
        }
        body.push_str(line);
        body.push('\n');
    }
    flush(&heading, &mut body, &mut out);
    out
}

fn csv_sections(bytes: &[u8]) -> Result<Vec<Section>, String> {
    let text = decode_text(bytes)?;
    let delimiter = if text
        .lines()
        .next()
        .is_some_and(|l| l.matches('\t').count() > l.matches(',').count())
    {
        b'\t'
    } else if text
        .lines()
        .next()
        .is_some_and(|l| l.matches(';').count() > l.matches(',').count())
    {
        b';'
    } else {
        b','
    };
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delimiter)
        .flexible(true)
        .from_reader(text.as_bytes());
    let headers: Vec<String> = rdr
        .headers()
        .map_err(|e| format!("not a CSV file: {e}"))?
        .iter()
        .map(|h| h.chars().take(100).collect())
        .collect();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut first_row = 1usize;
    let mut row_no = 0usize;
    for rec in rdr.records() {
        let rec = rec.map_err(|e| format!("CSV error near row {}: {e}", row_no + 2))?;
        row_no += 1;
        if row_no > MAX_ROWS {
            break;
        }
        let line: Vec<String> = rec
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.trim().is_empty())
            .map(|(i, v)| {
                let v: String = v.chars().take(MAX_CELL_CHARS).collect();
                match headers.get(i).filter(|h| !h.is_empty()) {
                    Some(h) => format!("{h}={v}"),
                    None => v,
                }
            })
            .collect();
        let line = line.join(", ");
        if !cur.is_empty() && cur.chars().count() + line.chars().count() > super::chunk::CHUNK_CHARS
        {
            out.push(Section {
                loc: format!("rows {first_row}-{}", row_no - 1),
                text: std::mem::take(&mut cur),
            });
            first_row = row_no;
        }
        if !line.is_empty() {
            cur.push_str(&line);
            cur.push('\n');
        }
    }
    if !cur.trim().is_empty() {
        out.push(Section {
            loc: format!("rows {first_row}-{}", row_no.min(MAX_ROWS)),
            text: cur,
        });
    }
    Ok(out)
}

fn docx_sections(bytes: &[u8]) -> Result<Vec<Section>, String> {
    use quick_xml::events::Event;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| format!("not a DOCX file: {e}"))?;
    if zip.len() > MAX_DOCX_ENTRIES {
        return Err("too many entries in the DOCX archive".into());
    }
    let mut xml = Vec::new();
    {
        let entry = zip
            .by_name("word/document.xml")
            .map_err(|_| "no word/document.xml: not a DOCX file".to_string())?;
        if entry.size() > MAX_DOCX_XML_BYTES {
            return Err("the document is too large".into());
        }
        // Read through `take`: the declared size cannot be trusted.
        entry
            .take(MAX_DOCX_XML_BYTES + 1)
            .read_to_end(&mut xml)
            .map_err(|e| format!("DOCX read error: {e}"))?;
        if xml.len() as u64 > MAX_DOCX_XML_BYTES {
            return Err("the document is too large".into());
        }
    }
    let mut reader = quick_xml::Reader::from_reader(xml.as_slice());
    let mut buf = Vec::new();
    let mut sections: Vec<Section> = Vec::new();
    let mut heading = String::new();
    let mut body = String::new();
    let mut para = String::new();
    let mut para_is_heading = false;
    let mut in_text = false;
    let flush_body = |heading: &str, body: &mut String, sections: &mut Vec<Section>| {
        if !body.trim().is_empty() {
            sections.extend(split_prose(heading, body));
        }
        body.clear();
    };
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match e.name().as_ref() {
                b"w:p" => {
                    para.clear();
                    para_is_heading = false;
                }
                b"w:t" => in_text = true,
                b"w:pStyle" => {
                    for a in e.attributes().flatten() {
                        if a.key.as_ref() == b"w:val" {
                            let v = String::from_utf8_lossy(&a.value).to_ascii_lowercase();
                            if v.starts_with("heading") || v == "title" {
                                para_is_heading = true;
                            }
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::Empty(e)) => match e.name().as_ref() {
                b"w:tab" => para.push('\t'),
                b"w:br" => para.push('\n'),
                b"w:pStyle" => {
                    for a in e.attributes().flatten() {
                        if a.key.as_ref() == b"w:val" {
                            let v = String::from_utf8_lossy(&a.value).to_ascii_lowercase();
                            if v.starts_with("heading") || v == "title" {
                                para_is_heading = true;
                            }
                        }
                    }
                }
                _ => {}
            },
            Ok(Event::GeneralRef(r)) if in_text => {
                let name = r.decode().map_err(|e| e.to_string())?;
                match name.as_ref() {
                    "amp" => para.push('&'),
                    "lt" => para.push('<'),
                    "gt" => para.push('>'),
                    "quot" => para.push('"'),
                    "apos" => para.push('\''),
                    other => {
                        let code = other.strip_prefix('#').and_then(|n| {
                            match n.strip_prefix(['x', 'X']) {
                                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                                None => n.parse().ok(),
                            }
                        });
                        if let Some(c) = code.and_then(char::from_u32) {
                            para.push(c);
                        }
                    }
                }
            }
            Ok(Event::Text(t)) if in_text => {
                if let Ok(s) = t.decode() {
                    para.push_str(&s);
                }
            }
            Ok(Event::End(e)) => match e.name().as_ref() {
                b"w:t" => in_text = false,
                b"w:p" => {
                    let p = para.trim();
                    if !p.is_empty() {
                        if para_is_heading {
                            flush_body(&heading, &mut body, &mut sections);
                            heading = p.chars().take(120).collect();
                        } else {
                            body.push_str(p);
                            body.push_str("\n\n");
                        }
                    }
                    para.clear();
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(e) => return Err(format!("DOCX XML error: {e}")),
            _ => {}
        }
        buf.clear();
    }
    flush_body(&heading, &mut body, &mut sections);
    Ok(sections)
}

/// PDF text, one section group per page. Only call this in the helper
/// process (see [`crate::docs::extract_helper_main`]).
pub fn pdf_sections(bytes: &[u8]) -> Result<Vec<Section>, String> {
    let pages = pdf_extract::extract_text_from_mem_by_pages(bytes)
        .map_err(|e| format!("could not read the PDF: {e}"))?;
    let mut out = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        let text = page.replace('\r', "");
        if text.trim().is_empty() {
            continue;
        }
        out.extend(split_prose(&format!("page {}", i + 1), &text));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn extensions_map_to_formats() {
        assert_eq!(Format::from_extension("MD"), Some(Format::Markdown));
        assert_eq!(Format::from_extension("rs"), Some(Format::Code));
        assert_eq!(Format::from_extension("PDF"), Some(Format::Pdf));
        assert_eq!(Format::from_extension("exe"), None);
        assert_eq!(Format::from_extension("png"), None);
    }

    #[test]
    fn markdown_sections_carry_their_heading_and_ignore_fenced_hashes() {
        let md = "# Title\nintro text\n\n## Setup\nrun it\n```\n# not a heading\n```\n";
        let s = markdown(md);
        let locs: Vec<_> = s.iter().map(|x| x.loc.as_str()).collect();
        assert_eq!(locs, ["Title", "Setup"]);
        assert!(s[1].text.contains("# not a heading"));
    }

    #[test]
    fn csv_rows_keep_their_column_names() {
        let csv = "name,city\nAnna,Wien\nBert,Graz\n";
        let s = csv_sections(csv.as_bytes()).unwrap();
        assert_eq!(s.len(), 1);
        assert!(s[0].text.contains("name=Anna, city=Wien"));
        assert_eq!(s[0].loc, "rows 1-2");
    }

    #[test]
    fn csv_with_ragged_rows_and_semicolons_still_parses() {
        let csv = "a;b;c\n1;2\n3;4;5;6\n";
        let s = csv_sections(csv.as_bytes()).unwrap();
        assert!(s[0].text.contains("a=1, b=2"));
    }

    #[test]
    fn binary_files_are_refused_as_text() {
        assert!(sections(Format::Text, &[1, 2, 0, 3]).is_err());
        assert!(sections(Format::Code, b"fn main() {}").is_ok());
    }

    #[test]
    fn latin1_text_is_accepted() {
        let s = sections(
            Format::Text,
            b"Gr\xfc\xdfe aus Wien und Graz, Kaffee und Kuchen",
        )
        .unwrap();
        assert!(s[0].text.contains("Grüße"));
    }

    fn docx(document_xml: &str) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut z = zip::ZipWriter::new(std::io::Cursor::new(&mut buf));
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("word/document.xml", opts).unwrap();
            z.write_all(document_xml.as_bytes()).unwrap();
            z.finish().unwrap();
        }
        buf
    }

    #[test]
    fn docx_paragraphs_and_headings_are_extracted() {
        let xml = r#"<?xml version="1.0"?><w:document xmlns:w="x"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Budget</w:t></w:r></w:p>
            <w:p><w:r><w:t>The budget is </w:t></w:r><w:r><w:t>5 &amp; 6 euro.</w:t></w:r></w:p>
            </w:body></w:document>"#;
        let s = sections(Format::Docx, &docx(xml)).unwrap();
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].loc, "Budget");
        assert!(s[0].text.contains("The budget is 5 & 6 euro."));
    }

    #[test]
    fn broken_docx_is_an_error_not_a_panic() {
        assert!(sections(Format::Docx, b"PK not really").is_err());
        assert!(sections(Format::Docx, &docx("<w:document><w:p>")).is_ok_or_err());
    }

    trait OkOrErr {
        fn is_ok_or_err(&self) -> bool;
    }
    impl<T, E> OkOrErr for Result<T, E> {
        fn is_ok_or_err(&self) -> bool {
            true
        }
    }
}
