//! Batching streamed text deltas.
//!
//! Local models emit 30 to 150 tokens per second, and each token is a tiny
//! string. Sending every one across the IPC boundary and re-rendering the
//! transcript for each wastes CPU and, in a WebView, memory churn. The
//! coalescer forwards the first delta at once (time to first token is what
//! the user feels) and then groups later deltas into at most one flush per
//! interval, or earlier when the buffer reaches a size limit.
//!
//! The type holds no clock and no timer: the caller passes `now` and must call
//! [`DeltaCoalescer::flush`] when [`DeltaCoalescer::deadline`] passes, and at
//! the end of the stream. That keeps it deterministic to test.

use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct DeltaCoalescer {
    interval: Duration,
    max_bytes: usize,
    buf: String,
    last_flush: Option<Instant>,
}

impl DeltaCoalescer {
    /// `interval` of 16 ms corresponds to one flush per 60 Hz frame.
    pub fn new(interval: Duration, max_bytes: usize) -> Self {
        Self {
            interval,
            max_bytes: max_bytes.max(1),
            buf: String::new(),
            last_flush: None,
        }
    }

    /// Adds `text`. Returns the batch to send now, if any.
    pub fn push(&mut self, text: &str, now: Instant) -> Option<String> {
        self.buf.push_str(text);
        let due = match self.last_flush {
            None => true, // first delta goes out immediately
            Some(t) => now.saturating_duration_since(t) >= self.interval,
        };
        if due || self.buf.len() >= self.max_bytes {
            return self.take(now);
        }
        None
    }

    /// Returns whatever is buffered, regardless of timing.
    pub fn flush(&mut self, now: Instant) -> Option<String> {
        self.take(now)
    }

    /// When the buffered text must be flushed at the latest; `None` if empty.
    pub fn deadline(&self) -> Option<Instant> {
        if self.buf.is_empty() {
            return None;
        }
        self.last_flush.map(|t| t + self.interval)
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    fn take(&mut self, now: Instant) -> Option<String> {
        if self.buf.is_empty() {
            return None;
        }
        self.last_flush = Some(now);
        Some(std::mem::take(&mut self.buf))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c() -> DeltaCoalescer {
        DeltaCoalescer::new(Duration::from_millis(16), 64)
    }

    #[test]
    fn first_delta_is_immediate() {
        let t0 = Instant::now();
        let mut co = c();
        assert_eq!(co.push("Hel", t0).as_deref(), Some("Hel"));
    }

    #[test]
    fn later_deltas_are_grouped_until_interval() {
        let t0 = Instant::now();
        let mut co = c();
        co.push("a", t0);
        assert_eq!(co.push("b", t0 + Duration::from_millis(3)), None);
        assert_eq!(co.push("c", t0 + Duration::from_millis(9)), None);
        assert_eq!(co.deadline(), Some(t0 + Duration::from_millis(16)));
        assert_eq!(
            co.push("d", t0 + Duration::from_millis(17)).as_deref(),
            Some("bcd")
        );
        assert!(co.is_empty());
        assert_eq!(co.deadline(), None);
    }

    #[test]
    fn size_limit_forces_flush() {
        let t0 = Instant::now();
        let mut co = c();
        co.push("a", t0);
        let big = "x".repeat(80);
        assert_eq!(co.push(&big, t0).as_deref(), Some(big.as_str()));
    }

    #[test]
    fn flush_drains_and_keeps_order() {
        let t0 = Instant::now();
        let mut co = c();
        co.push("a", t0);
        co.push("b", t0);
        co.push("c", t0);
        assert_eq!(co.flush(t0).as_deref(), Some("bc"));
        assert_eq!(co.flush(t0), None);
    }

    #[test]
    fn rate_is_bounded_at_100_tokens_per_second() {
        // 100 tokens/s for 10 s, one token every 10 ms, 16 ms interval.
        let t0 = Instant::now();
        let mut co = c();
        let mut sent = 0usize;
        let mut text = String::new();
        for i in 0..1000u64 {
            let now = t0 + Duration::from_millis(i * 10);
            if let Some(b) = co.push("t", now) {
                sent += 1;
                text.push_str(&b);
            }
        }
        if let Some(b) = co.flush(t0 + Duration::from_secs(11)) {
            sent += 1;
            text.push_str(&b);
        }
        assert_eq!(text.len(), 1000, "no text lost");
        assert!(sent <= 520, "flushes: {sent}"); // one per 20 ms tick, not per token
        assert!(sent >= 400);
    }
}
