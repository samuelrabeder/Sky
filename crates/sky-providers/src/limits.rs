//! What a server says about the limits of an account: rate-limit headers on
//! its responses, and balance or spending from its account endpoint.
//!
//! Everything here is reported by the server. Nothing is estimated, and a
//! value a server leaves out stays unknown.

use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header::HeaderMap;
use serde::Serialize;

/// Most limits kept from one response, and the longest name of one.
const MAX_LIMITS: usize = 12;
const MAX_NAME: usize = 40;

/// One limit, for example requests or input tokens per period.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimit {
    /// The server's name for it in lowercase: `requests`, `tokens`,
    /// `input-tokens` and so on.
    pub name: String,
    pub limit: Option<u64>,
    pub remaining: Option<u64>,
    /// When the full amount is available again (milliseconds since the Unix
    /// epoch).
    pub resets_at: Option<u64>,
}

/// The limits on the most recent response that carried any.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RateLimits {
    /// Milliseconds since the Unix epoch.
    pub observed_at: u64,
    pub limits: Vec<RateLimit>,
}

/// Credit of an account in one currency, as its provider reports it.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountBalance {
    /// `USD`, `CNY` and so on, or `credits`.
    pub currency: String,
    /// What is left to spend.
    pub remaining: Option<f64>,
    /// Spending limit of the key; `None` when there is none.
    pub limit: Option<f64>,
    pub used_today: Option<f64>,
    pub used_this_week: Option<f64>,
    pub used_this_month: Option<f64>,
}

/// Holds the latest [`RateLimits`] of one provider.
#[derive(Default)]
pub(crate) struct LimitStore(Mutex<Option<RateLimits>>);

impl LimitStore {
    pub(crate) fn observe(&self, headers: &HeaderMap) {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
        if let Some(found) = parse(headers, now) {
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(found);
        }
    }

    pub(crate) fn latest(&self) -> Option<RateLimits> {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

enum Field {
    Limit,
    Remaining,
    Reset,
}

/// Splits `x-ratelimit-remaining-tokens` and
/// `anthropic-ratelimit-tokens-remaining` into the limit's name and field.
fn split_name(header: &str) -> Option<(&str, Field)> {
    let field = |word: &str| match word {
        "limit" => Some(Field::Limit),
        "remaining" => Some(Field::Remaining),
        "reset" => Some(Field::Reset),
        _ => None,
    };
    let (name, field) = if let Some(rest) = header.strip_prefix("x-ratelimit-") {
        match rest.split_once('-') {
            Some((word, name)) => (name, field(word)?),
            None => ("requests", field(rest)?),
        }
    } else {
        let rest = header.strip_prefix("anthropic-ratelimit-")?;
        let (name, word) = rest.rsplit_once('-')?;
        (name, field(word)?)
    };
    (!name.is_empty() && name.len() <= MAX_NAME).then_some((name, field))
}

fn parse(headers: &HeaderMap, now: u64) -> Option<RateLimits> {
    let mut limits: Vec<RateLimit> = Vec::new();
    for (header, value) in headers {
        let Some((name, field)) = split_name(header.as_str()) else {
            continue;
        };
        let Ok(value) = value.to_str() else { continue };
        let value = value.trim();
        let entry = match limits.iter().position(|l| l.name == name) {
            Some(i) => &mut limits[i],
            None if limits.len() == MAX_LIMITS => continue,
            None => {
                limits.push(RateLimit {
                    name: name.to_owned(),
                    limit: None,
                    remaining: None,
                    resets_at: None,
                });
                limits.last_mut()?
            }
        };
        match field {
            Field::Limit => entry.limit = value.parse().ok(),
            Field::Remaining => entry.remaining = value.parse().ok(),
            Field::Reset => entry.resets_at = reset_time(value, now),
        }
    }
    // Without a number there is nothing to show.
    limits.retain(|l| l.limit.is_some() || l.remaining.is_some());
    limits.sort_by(|a, b| a.name.cmp(&b.name));
    (!limits.is_empty()).then_some(RateLimits {
        observed_at: now,
        limits,
    })
}

/// A reset is a duration (`6m0s`, `120ms`), an RFC 3339 time in UTC, or a
/// Unix time in milliseconds. Bare small numbers have no documented unit and
/// are ignored.
fn reset_time(value: &str, now: u64) -> Option<u64> {
    if let Ok(n) = value.parse::<u64>() {
        return (n > 1_000_000_000_000).then_some(n);
    }
    if let Some(d) = parse_duration(value) {
        return now.checked_add(u64::try_from(d.as_millis()).ok()?);
    }
    parse_utc(value)
}

fn parse_duration(value: &str) -> Option<Duration> {
    let mut rest = value;
    let mut seconds = 0.0_f64;
    if rest.is_empty() {
        return None;
    }
    while !rest.is_empty() {
        let digits = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .filter(|n| *n > 0)?;
        let amount: f64 = rest[..digits].parse().ok()?;
        rest = &rest[digits..];
        // `ms` before `m`.
        let (unit, factor) = [
            ("ms", 0.001),
            ("d", 86_400.0),
            ("h", 3600.0),
            ("m", 60.0),
            ("s", 1.0),
        ]
        .into_iter()
        .find(|(unit, _)| rest.starts_with(unit))?;
        seconds += amount * factor;
        rest = &rest[unit.len()..];
    }
    Duration::try_from_secs_f64(seconds).ok()
}

/// `2026-12-27T22:40:00Z`, with or without fractional seconds.
fn parse_utc(value: &str) -> Option<u64> {
    let (date, time) = value.strip_suffix('Z')?.split_once('T')?;
    let numbers = |s: &str, sep: char| -> Option<[u64; 3]> {
        let mut parts = s.split(sep).map(|p| p.parse::<u64>().ok());
        let found = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(found)
    };
    let [year, month, day] = numbers(date, '-')?;
    let [hour, minute, second] = numbers(time.split('.').next()?, ':')?;
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    // Days since 1970-01-01 in the Gregorian calendar, counted in years that
    // start in March so that the leap day comes last.
    let (y, m) = if month > 2 {
        (year, month - 3)
    } else {
        (year - 1, month + 9)
    };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1 - 719_468;
    Some((((days * 24 + hour) * 60 + minute) * 60 + second) * 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::header::{HeaderName, HeaderValue};

    const NOW: u64 = 1_800_000_000_000;

    fn headers(list: &[(&str, &str)]) -> HeaderMap {
        list.iter()
            .map(|(k, v)| {
                (
                    HeaderName::from_bytes(k.as_bytes()).unwrap(),
                    HeaderValue::from_str(v).unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn reads_the_openai_style() {
        let found = parse(
            &headers(&[
                ("x-ratelimit-limit-requests", "60"),
                ("x-ratelimit-remaining-requests", "59"),
                ("x-ratelimit-reset-requests", "1s"),
                ("x-ratelimit-limit-tokens", "150000"),
                ("x-ratelimit-remaining-tokens", "149984"),
                ("x-ratelimit-reset-tokens", "6m0s"),
                ("content-type", "text/event-stream"),
            ]),
            NOW,
        )
        .unwrap();
        assert_eq!(found.observed_at, NOW);
        assert_eq!(
            found.limits,
            [
                RateLimit {
                    name: "requests".into(),
                    limit: Some(60),
                    remaining: Some(59),
                    resets_at: Some(NOW + 1000),
                },
                RateLimit {
                    name: "tokens".into(),
                    limit: Some(150_000),
                    remaining: Some(149_984),
                    resets_at: Some(NOW + 360_000),
                },
            ]
        );
    }

    #[test]
    fn reads_the_anthropic_style() {
        let found = parse(
            &headers(&[
                ("anthropic-ratelimit-input-tokens-limit", "30000"),
                ("anthropic-ratelimit-input-tokens-remaining", "29000"),
                (
                    "anthropic-ratelimit-input-tokens-reset",
                    "2026-12-27T22:40:00Z",
                ),
            ]),
            NOW,
        )
        .unwrap();
        assert_eq!(found.limits.len(), 1);
        assert_eq!(found.limits[0].name, "input-tokens");
        assert_eq!(found.limits[0].remaining, Some(29_000));
        assert_eq!(found.limits[0].resets_at, Some(1_798_411_200_000));
    }

    #[test]
    fn reads_headers_without_a_name() {
        let found = parse(
            &headers(&[
                ("x-ratelimit-limit", "20"),
                ("x-ratelimit-remaining", "0"),
                ("x-ratelimit-reset", "1800000060000"),
            ]),
            NOW,
        )
        .unwrap();
        assert_eq!(found.limits[0].name, "requests");
        assert_eq!(found.limits[0].resets_at, Some(NOW + 60_000));
    }

    #[test]
    fn nothing_usable_is_nothing() {
        assert_eq!(parse(&HeaderMap::new(), NOW), None);
        assert_eq!(
            parse(
                &headers(&[
                    ("x-ratelimit-limit-tokens", "many"),
                    ("x-ratelimit-reset-tokens", "5s"),
                    ("x-ratelimit-foo-tokens", "1"),
                    ("x-ratelimit-", "1"),
                ]),
                NOW
            ),
            None
        );
    }

    #[test]
    fn a_server_cannot_fill_the_list() {
        let many: Vec<(String, &str)> = (0..100)
            .map(|i| (format!("x-ratelimit-limit-n{i}"), "1"))
            .chain([(format!("x-ratelimit-limit-{}", "x".repeat(200)), "1")])
            .collect();
        let many: Vec<(&str, &str)> = many.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        assert_eq!(
            parse(&headers(&many), NOW).unwrap().limits.len(),
            MAX_LIMITS
        );
    }

    #[test]
    fn reset_formats() {
        assert_eq!(reset_time("120ms", NOW), Some(NOW + 120));
        assert_eq!(reset_time("1h2m3.5s", NOW), Some(NOW + 3_723_500));
        assert_eq!(reset_time("1970-01-01T00:00:00Z", NOW), Some(0));
        assert_eq!(
            reset_time("2024-02-29T12:00:00.250Z", NOW),
            Some(1_709_208_000_000)
        );
        for bad in [
            "",
            "s",
            "5",
            "5x",
            "2026-13-01T00:00:00Z",
            "2026-01-01",
            "-1s",
        ] {
            assert_eq!(reset_time(bad, NOW), None, "{bad:?}");
        }
    }

    #[test]
    fn the_latest_limits_stay_when_a_response_has_none() {
        let store = LimitStore::default();
        assert_eq!(store.latest(), None);
        store.observe(&headers(&[("x-ratelimit-remaining-tokens", "7")]));
        store.observe(&HeaderMap::new());
        assert_eq!(store.latest().unwrap().limits[0].remaining, Some(7));
    }
}
