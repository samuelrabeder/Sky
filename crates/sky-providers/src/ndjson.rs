/// Longest single NDJSON record accepted from a server, in bytes.
pub(crate) const MAX_LINE_BYTES: usize = 4 * 1024 * 1024;

/// A record exceeded the decoder's size limit.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct LineTooLong {
    pub(crate) limit: usize,
}

/// Splits a byte stream into newline-delimited records, tolerating records
/// that span multiple network chunks. A record longer than the configured
/// limit is an error, so a misbehaving server cannot make us buffer without
/// bound.
pub(crate) struct NdjsonDecoder {
    buf: Vec<u8>,
    max_line: usize,
}

impl Default for NdjsonDecoder {
    fn default() -> Self {
        Self::with_limit(MAX_LINE_BYTES)
    }
}

impl NdjsonDecoder {
    pub(crate) fn with_limit(max_line: usize) -> Self {
        Self {
            buf: Vec::new(),
            max_line,
        }
    }

    /// Feeds a chunk and returns every complete, non-blank line it closed.
    pub(crate) fn push(&mut self, chunk: &[u8]) -> Result<Vec<Vec<u8>>, LineTooLong> {
        let too_long = LineTooLong {
            limit: self.max_line,
        };
        let mut lines = Vec::new();
        let mut rest = chunk;
        while let Some(pos) = rest.iter().position(|&b| b == b'\n') {
            let (head, tail) = rest.split_at(pos);
            rest = &tail[1..];
            if self.buf.len() + head.len() > self.max_line {
                return Err(too_long);
            }
            self.buf.extend_from_slice(head);
            let mut line = std::mem::take(&mut self.buf);
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if !line.iter().all(u8::is_ascii_whitespace) {
                lines.push(line);
            }
        }
        if self.buf.len() + rest.len() > self.max_line {
            return Err(too_long);
        }
        self.buf.extend_from_slice(rest);
        Ok(lines)
    }

    /// Returns a trailing record that was not newline-terminated, if any.
    pub(crate) fn finish(&mut self) -> Option<Vec<u8>> {
        let rest = std::mem::take(&mut self.buf);
        (!rest.iter().all(u8::is_ascii_whitespace)).then_some(rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_complete_lines() {
        let mut d = NdjsonDecoder::default();
        assert_eq!(
            d.push(b"{\"a\":1}\n{\"b\":2}\n").unwrap(),
            vec![b"{\"a\":1}".to_vec(), b"{\"b\":2}".to_vec()]
        );
        assert_eq!(d.finish(), None);
    }

    #[test]
    fn joins_records_across_chunks() {
        let mut d = NdjsonDecoder::default();
        assert!(d.push(b"{\"a\":").unwrap().is_empty());
        assert_eq!(
            d.push(b"1}\r\n\n{\"b\"").unwrap(),
            vec![b"{\"a\":1}".to_vec()]
        );
        assert_eq!(d.finish(), Some(b"{\"b\"".to_vec()));
    }

    #[test]
    fn handles_multibyte_utf8_split() {
        let text = "{\"c\":\"über\"}\n".as_bytes();
        let mut d = NdjsonDecoder::default();
        assert!(d.push(&text[..8]).unwrap().is_empty());
        let lines = d.push(&text[8..]).unwrap();
        assert_eq!(std::str::from_utf8(&lines[0]).unwrap(), "{\"c\":\"über\"}");
    }

    #[test]
    fn rejects_an_unterminated_record_over_the_limit() {
        let mut d = NdjsonDecoder::with_limit(8);
        assert!(d.push(b"12345678").unwrap().is_empty());
        assert_eq!(d.push(b"9"), Err(LineTooLong { limit: 8 }));
    }

    #[test]
    fn rejects_a_terminated_record_over_the_limit() {
        let mut d = NdjsonDecoder::with_limit(8);
        assert_eq!(d.push(b"123456789\n"), Err(LineTooLong { limit: 8 }));
    }

    #[test]
    fn accepts_records_exactly_at_the_limit() {
        let mut d = NdjsonDecoder::with_limit(8);
        assert_eq!(d.push(b"12345678\nabcdefgh\n").unwrap().len(), 2);
    }

    #[test]
    fn limit_applies_per_record_not_per_stream() {
        let mut d = NdjsonDecoder::with_limit(8);
        for _ in 0..100 {
            assert_eq!(d.push(b"1234567\n").unwrap().len(), 1);
        }
    }
}
