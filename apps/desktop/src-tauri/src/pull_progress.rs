//! Rate limiting of download progress events.
//!
//! A pull streams one record per few kilobytes, which can be thousands per
//! second. The UI only needs a handful of updates per second, so progress
//! records are coalesced to at most one per [`MIN_INTERVAL`]. Nothing that
//! matters is dropped: the first event, every status change and the last
//! progress before the stream ends (success, error or plain end) always go
//! out.

use std::time::{Duration, Instant};

use sky_providers::PullEvent;

/// About ten progress updates per second.
pub const MIN_INTERVAL: Duration = Duration::from_millis(100);

#[derive(Default)]
pub struct ProgressCoalescer {
    last_sent: Option<Instant>,
    last_status: Option<String>,
    /// The newest progress record that was not forwarded yet.
    held: Option<PullEvent>,
}

impl ProgressCoalescer {
    /// Takes the next event of the stream and returns what to forward now
    /// (in order).
    pub fn offer(&mut self, event: PullEvent, now: Instant) -> Vec<PullEvent> {
        match event {
            PullEvent::Done => {
                let mut out: Vec<_> = self.held.take().into_iter().collect();
                out.push(PullEvent::Done);
                out
            }
            PullEvent::Progress { ref status, .. } => {
                let status_changed = self.last_status.as_deref() != Some(status.as_str());
                let due = self
                    .last_sent
                    .is_none_or(|t| now.saturating_duration_since(t) >= MIN_INTERVAL);
                self.last_status = Some(status.clone());
                if status_changed || due {
                    // The held record belongs to the previous status (or is
                    // superseded); forward it first on a status change.
                    let mut out = Vec::new();
                    if status_changed {
                        out.extend(self.held.take());
                    } else {
                        self.held = None;
                    }
                    out.push(event);
                    self.last_sent = Some(now);
                    out
                } else {
                    self.held = Some(event);
                    Vec::new()
                }
            }
        }
    }

    /// The last held progress record, to forward before an error or when the
    /// stream ends without a `Done`.
    pub fn finish(&mut self) -> Option<PullEvent> {
        self.held.take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn progress(status: &str, completed: u64) -> PullEvent {
        PullEvent::Progress {
            status: status.into(),
            digest: None,
            total: Some(100),
            completed: Some(completed),
        }
    }

    #[test]
    fn first_event_and_status_changes_always_go_out() {
        let t0 = Instant::now();
        let mut c = ProgressCoalescer::default();
        assert_eq!(
            c.offer(progress("pulling a", 1), t0),
            [progress("pulling a", 1)]
        );
        // Same status inside the interval is held.
        assert!(c.offer(progress("pulling a", 2), t0).is_empty());
        // A status change flushes the held record, then sends the new one.
        assert_eq!(
            c.offer(progress("verifying", 0), t0),
            [progress("pulling a", 2), progress("verifying", 0)]
        );
    }

    #[test]
    fn at_most_one_progress_per_interval_and_the_last_is_kept() {
        let t0 = Instant::now();
        let mut c = ProgressCoalescer::default();
        let mut sent = c.offer(progress("pulling", 0), t0);
        for i in 1..=1000u64 {
            // 1000 events across one second.
            let now = t0 + Duration::from_millis(i);
            sent.extend(c.offer(progress("pulling", i), now));
        }
        assert!(sent.len() <= 12, "{} events forwarded", sent.len());
        assert!(sent.len() >= 9, "{} events forwarded", sent.len());
        sent.extend(c.finish());
        assert_eq!(sent.last(), Some(&progress("pulling", 1000)));
    }

    #[test]
    fn done_flushes_the_last_progress_first() {
        let t0 = Instant::now();
        let mut c = ProgressCoalescer::default();
        c.offer(progress("pulling", 1), t0);
        assert!(c.offer(progress("pulling", 99), t0).is_empty());
        assert_eq!(
            c.offer(PullEvent::Done, t0),
            [progress("pulling", 99), PullEvent::Done]
        );
        assert_eq!(c.finish(), None);
    }

    #[test]
    fn finish_returns_the_held_record_for_the_error_path() {
        let t0 = Instant::now();
        let mut c = ProgressCoalescer::default();
        c.offer(progress("pulling", 1), t0);
        c.offer(progress("pulling", 50), t0);
        assert_eq!(c.finish(), Some(progress("pulling", 50)));
        assert_eq!(c.finish(), None);
    }

    #[test]
    fn done_alone_passes_through() {
        let mut c = ProgressCoalescer::default();
        assert_eq!(c.offer(PullEvent::Done, Instant::now()), [PullEvent::Done]);
    }
}
