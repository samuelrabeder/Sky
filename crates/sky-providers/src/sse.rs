//! Incremental decoder for `text/event-stream` bodies (server-sent events).
//!
//! Handles the parts of the format the supported APIs use: `event`, `data`
//! and `id` fields, multi-line data, comment lines, `\n`, `\r\n` and bare `\r`
//! line endings, a leading byte-order mark, and chunk boundaries anywhere in
//! the input (including inside multi-byte characters). Memory use is bounded:
//! a single line or a single event larger than the limit is an error.

/// Largest accepted line or event, in bytes.
pub(crate) const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;

/// One dispatched server-sent event.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct SseEvent {
    /// Value of the last `event:` field, if any.
    pub(crate) event: Option<String>,
    /// All `data:` lines joined with `\n`.
    pub(crate) data: String,
    /// Value of the last `id:` field, if any.
    pub(crate) id: Option<String>,
}

/// A line or event exceeded the decoder's size limit.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct EventTooLarge {
    pub(crate) limit: usize,
}

pub(crate) struct SseDecoder {
    line: Vec<u8>,
    /// The previous byte was `\r`, so a directly following `\n` belongs to it.
    skip_lf: bool,
    at_start: bool,
    event: Option<String>,
    data: String,
    has_data: bool,
    id: Option<String>,
    max_bytes: usize,
}

impl Default for SseDecoder {
    fn default() -> Self {
        Self::with_limit(MAX_EVENT_BYTES)
    }
}

impl SseDecoder {
    pub(crate) fn with_limit(max_bytes: usize) -> Self {
        Self {
            line: Vec::new(),
            skip_lf: false,
            at_start: true,
            event: None,
            data: String::new(),
            has_data: false,
            id: None,
            max_bytes,
        }
    }

    /// Feeds a chunk and returns every event it completed.
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Result<Vec<SseEvent>, EventTooLarge> {
        let mut events = Vec::new();
        for &byte in chunk {
            if self.skip_lf {
                self.skip_lf = false;
                if byte == b'\n' {
                    continue;
                }
            }
            match byte {
                b'\r' => {
                    self.skip_lf = true;
                    self.end_line(&mut events)?;
                }
                b'\n' => self.end_line(&mut events)?,
                _ => {
                    if self.line.len() >= self.max_bytes {
                        return Err(EventTooLarge {
                            limit: self.max_bytes,
                        });
                    }
                    self.line.push(byte);
                }
            }
        }
        Ok(events)
    }

    /// Flushes the input's end. An event that was not closed by a blank line
    /// is still delivered: some servers omit the final blank line, and a
    /// truncated payload fails later when its JSON is parsed.
    pub(crate) fn finish(&mut self) -> Result<Option<SseEvent>, EventTooLarge> {
        let mut events = Vec::new();
        if !self.line.is_empty() {
            self.end_line(&mut events)?;
        }
        self.dispatch(&mut events);
        Ok(events.into_iter().next_back())
    }

    fn end_line(&mut self, events: &mut Vec<SseEvent>) -> Result<(), EventTooLarge> {
        let raw = std::mem::take(&mut self.line);
        let mut text = String::from_utf8_lossy(&raw).into_owned();
        if self.at_start {
            self.at_start = false;
            if let Some(rest) = text.strip_prefix('\u{feff}') {
                text = rest.to_owned();
            }
        }
        if text.is_empty() {
            self.dispatch(events);
            return Ok(());
        }
        if text.starts_with(':') {
            return Ok(());
        }
        let (field, value) = match text.split_once(':') {
            Some((field, value)) => (field, value.strip_prefix(' ').unwrap_or(value)),
            None => (text.as_str(), ""),
        };
        match field {
            "event" => self.event = Some(value.to_owned()),
            "id" if !value.contains('\0') => self.id = Some(value.to_owned()),
            "data" => {
                // +1 for the joining newline.
                if self.data.len() + value.len() + 1 > self.max_bytes {
                    return Err(EventTooLarge {
                        limit: self.max_bytes,
                    });
                }
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            _ => {}
        }
        Ok(())
    }

    fn dispatch(&mut self, events: &mut Vec<SseEvent>) {
        let event = self.event.take();
        let id = self.id.clone();
        let has_data = std::mem::take(&mut self.has_data);
        let data = std::mem::take(&mut self.data);
        if has_data {
            events.push(SseEvent { event, data, id });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode_all(chunks: &[&[u8]]) -> Vec<SseEvent> {
        let mut d = SseDecoder::default();
        let mut out = Vec::new();
        for c in chunks {
            out.extend(d.push(c).unwrap());
        }
        out.extend(d.finish().unwrap());
        out
    }

    fn data(events: &[SseEvent]) -> Vec<&str> {
        events.iter().map(|e| e.data.as_str()).collect()
    }

    #[test]
    fn parses_simple_events() {
        let events = decode_all(&[b"data: one\n\ndata: two\n\n"]);
        assert_eq!(data(&events), ["one", "two"]);
        assert_eq!(events[0].event, None);
    }

    #[test]
    fn parses_event_name_and_id() {
        let events = decode_all(&[b"event: message_start\nid: 7\ndata: {}\n\n"]);
        assert_eq!(events[0].event.as_deref(), Some("message_start"));
        assert_eq!(events[0].id.as_deref(), Some("7"));
        assert_eq!(events[0].data, "{}");
    }

    #[test]
    fn joins_multi_line_data_with_newlines() {
        let events = decode_all(&[b"data: a\ndata: b\ndata:\ndata: c\n\n"]);
        assert_eq!(events[0].data, "a\nb\n\nc");
    }

    #[test]
    fn ignores_comments_and_unknown_fields() {
        let events = decode_all(&[b": keep-alive\nretry: 5000\nfoo: bar\ndata: x\n\n"]);
        assert_eq!(data(&events), ["x"]);
    }

    #[test]
    fn handles_crlf_cr_and_mixed_line_endings() {
        assert_eq!(
            data(&decode_all(&[b"data: a\r\n\r\ndata: b\r\r"])),
            ["a", "b"]
        );
        assert_eq!(
            data(&decode_all(&[b"data: a\n\r\ndata: b\r\n\n"])),
            ["a", "b"]
        );
    }

    #[test]
    fn crlf_split_between_chunks_is_one_line_break() {
        let events = decode_all(&[b"data: a\r", b"\n\r", b"\ndata: b\n\n"]);
        assert_eq!(data(&events), ["a", "b"]);
    }

    #[test]
    fn handles_arbitrary_chunk_splits() {
        let text = "event: x\ndata: héllo wörld\n\ndata: second\n\n".as_bytes();
        for split in 1..text.len() {
            let events = decode_all(&[&text[..split], &text[split..]]);
            assert_eq!(data(&events), ["héllo wörld", "second"], "split {split}");
            assert_eq!(events[0].event.as_deref(), Some("x"));
        }
        // Byte-at-a-time, as the worst case.
        let singles: Vec<&[u8]> = text.chunks(1).collect();
        assert_eq!(data(&decode_all(&singles)), ["héllo wörld", "second"]);
    }

    #[test]
    fn field_without_colon_and_value_without_space() {
        let events = decode_all(&[b"data\n\ndata:x\n\ndata:  y\n\n"]);
        // `data` with no value dispatches an empty event; extra spaces stay.
        assert_eq!(data(&events), ["", "x", " y"]);
    }

    #[test]
    fn blank_lines_without_data_dispatch_nothing() {
        assert!(decode_all(&[b"\n\n\nevent: ping\n\n"]).is_empty());
    }

    #[test]
    fn event_name_does_not_leak_into_the_next_event() {
        let events = decode_all(&[b"event: a\ndata: 1\n\ndata: 2\n\n"]);
        assert_eq!(events[0].event.as_deref(), Some("a"));
        assert_eq!(events[1].event, None);
    }

    #[test]
    fn strips_a_leading_byte_order_mark() {
        let events = decode_all(&[b"\xEF\xBB\xBFdata: x\n\n"]);
        assert_eq!(data(&events), ["x"]);
    }

    #[test]
    fn unterminated_final_event_is_delivered_on_finish() {
        let events = decode_all(&[b"data: a\n\ndata: tail"]);
        assert_eq!(data(&events), ["a", "tail"]);
    }

    #[test]
    fn invalid_utf8_is_replaced_not_fatal() {
        let events = decode_all(&[b"data: a\xFFb\n\n"]);
        assert_eq!(events[0].data, "a\u{fffd}b");
    }

    #[test]
    fn rejects_an_overlong_line() {
        let mut d = SseDecoder::with_limit(8);
        assert!(d.push(b"data: 12").unwrap().is_empty());
        assert_eq!(d.push(b"3"), Err(EventTooLarge { limit: 8 }));
    }

    #[test]
    fn rejects_an_event_whose_data_lines_add_up_past_the_limit() {
        let mut d = SseDecoder::with_limit(12);
        assert!(d.push(b"data: 123456\n").unwrap().is_empty());
        assert_eq!(d.push(b"data: 123456\n"), Err(EventTooLarge { limit: 12 }));
    }

    #[test]
    fn limit_applies_per_event_not_per_stream() {
        let mut d = SseDecoder::with_limit(16);
        for _ in 0..100 {
            assert_eq!(d.push(b"data: 1234567\n\n").unwrap().len(), 1);
        }
    }
}
