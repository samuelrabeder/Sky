//! Retry of the initial request of a chat.
//!
//! Only the request that opens a stream is retried. Once a stream has been
//! handed to the caller it is never replayed, so no output is ever duplicated.

use std::future::Future;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::ProviderError;

/// Backoff settings for the initial request of a chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Total attempts including the first one; `1` disables retrying.
    pub max_attempts: u32,
    /// Delay before the first retry; doubles for every further one.
    pub base_delay: Duration,
    /// Longest wait between attempts. A server that asks for a longer wait
    /// (`Retry-After`) is not retried: the error is returned right away.
    pub max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            base_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(20),
        }
    }
}

impl RetryPolicy {
    /// One attempt, no retry.
    pub const fn no_retry() -> Self {
        Self {
            max_attempts: 1,
            base_delay: Duration::ZERO,
            max_delay: Duration::ZERO,
        }
    }

    /// Whether `err` is worth another attempt at all. Timeouts are not
    /// retried: they already consumed their whole waiting budget.
    fn retries(err: &ProviderError) -> bool {
        err.is_retryable() && !matches!(err, ProviderError::Timeout { .. })
    }

    /// Wait before the retry that follows failed attempt number
    /// `failed_attempt` (1-based), or `None` to give up. `jitter` is in
    /// `0.0..=1.0`; the exponential delay is scaled into its upper half.
    pub(crate) fn delay_after(
        &self,
        failed_attempt: u32,
        err: &ProviderError,
        jitter: f64,
    ) -> Option<Duration> {
        if failed_attempt >= self.max_attempts || !Self::retries(err) {
            return None;
        }
        if let Some(wait) = err.retry_after() {
            return (wait <= self.max_delay).then_some(wait);
        }
        let exponent = failed_attempt.saturating_sub(1).min(16);
        let backoff = self
            .base_delay
            .saturating_mul(1u32 << exponent)
            .min(self.max_delay);
        Some(backoff.mul_f64(0.5 + 0.5 * jitter.clamp(0.0, 1.0)))
    }
}

/// Pseudo-random fraction in `0.0..1.0` derived from the clock, so that
/// several clients that failed together do not retry in lockstep. It needs
/// no randomness quality beyond that.
fn jitter_fraction() -> f64 {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos());
    let mut x = nanos ^ COUNTER.fetch_add(0x9e37_79b9, Ordering::Relaxed);
    // xorshift scramble so adjacent clock readings spread out.
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    f64::from(x) / (f64::from(u32::MAX) + 1.0)
}

/// Runs `op` until it succeeds, fails with an error that is not worth
/// retrying, or the policy gives up. Returns the last error.
pub(crate) async fn retry_initial<T, F, Fut>(
    policy: &RetryPolicy,
    mut op: F,
) -> Result<T, ProviderError>
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<T, ProviderError>>,
{
    let mut attempt = 1;
    loop {
        let err = match op().await {
            Ok(value) => return Ok(value),
            Err(err) => err,
        };
        match policy.delay_after(attempt, &err, jitter_fraction()) {
            Some(delay) => {
                tokio::time::sleep(delay).await;
                attempt += 1;
            }
            None => return Err(err),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn http(status: u16) -> ProviderError {
        ProviderError::Http {
            provider: "p".into(),
            status,
            message: String::new(),
        }
    }

    fn limited(wait: Option<Duration>) -> ProviderError {
        ProviderError::RateLimited {
            provider: "p".into(),
            message: String::new(),
            retry_after: wait,
        }
    }

    fn fast() -> RetryPolicy {
        RetryPolicy {
            max_attempts: 3,
            base_delay: Duration::from_millis(1),
            max_delay: Duration::from_millis(10),
        }
    }

    #[test]
    fn backoff_doubles_is_capped_and_jittered() {
        let p = RetryPolicy::default();
        let e = http(503);
        assert_eq!(p.delay_after(1, &e, 1.0), Some(Duration::from_millis(500)));
        assert_eq!(p.delay_after(2, &e, 1.0), Some(Duration::from_millis(1000)));
        assert_eq!(p.delay_after(1, &e, 0.0), Some(Duration::from_millis(250)));
        let wide = RetryPolicy {
            max_attempts: 40,
            ..p
        };
        assert_eq!(wide.delay_after(30, &e, 1.0), Some(Duration::from_secs(20)));
    }

    #[test]
    fn gives_up_after_max_attempts_and_for_permanent_errors() {
        let p = RetryPolicy::default();
        assert_eq!(p.delay_after(3, &http(503), 0.5), None);
        assert_eq!(p.delay_after(1, &http(400), 0.5), None);
        assert_eq!(
            p.delay_after(
                1,
                &ProviderError::Auth {
                    provider: "p".into(),
                    message: String::new()
                },
                0.5
            ),
            None
        );
        let timeout = ProviderError::Timeout {
            provider: "p".into(),
            message: String::new(),
        };
        assert_eq!(p.delay_after(1, &timeout, 0.5), None);
        assert_eq!(
            RetryPolicy::no_retry().delay_after(1, &http(503), 0.5),
            None
        );
    }

    #[test]
    fn honours_retry_after_up_to_the_cap() {
        let p = RetryPolicy::default();
        assert_eq!(
            p.delay_after(1, &limited(Some(Duration::from_secs(7))), 0.0),
            Some(Duration::from_secs(7))
        );
        assert_eq!(
            p.delay_after(1, &limited(Some(Duration::from_secs(20))), 0.0),
            Some(Duration::from_secs(20))
        );
        assert_eq!(
            p.delay_after(1, &limited(Some(Duration::from_secs(21))), 0.0),
            None
        );
        // Without a hint a rate limit uses the normal backoff.
        assert_eq!(
            p.delay_after(1, &limited(None), 1.0),
            Some(Duration::from_millis(500))
        );
    }

    #[test]
    fn jitter_stays_in_range() {
        for _ in 0..1000 {
            let j = jitter_fraction();
            assert!((0.0..1.0).contains(&j), "{j}");
        }
    }

    #[tokio::test]
    async fn retries_until_success() {
        let calls = AtomicUsize::new(0);
        let result = retry_initial(&fast(), || async {
            if calls.fetch_add(1, Ordering::SeqCst) < 2 {
                Err(http(503))
            } else {
                Ok("ok")
            }
        })
        .await;
        assert_eq!(result.unwrap(), "ok");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn returns_the_last_error_after_the_attempt_limit() {
        let calls = AtomicUsize::new(0);
        let result: Result<(), _> = retry_initial(&fast(), || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(http(500))
        })
        .await;
        assert_eq!(result.unwrap_err().code(), "http");
        assert_eq!(calls.load(Ordering::SeqCst), 3);
    }

    #[tokio::test]
    async fn does_not_retry_permanent_errors() {
        let calls = AtomicUsize::new(0);
        let result: Result<(), _> = retry_initial(&fast(), || async {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(http(400))
        })
        .await;
        assert!(result.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
