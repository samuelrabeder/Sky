//! Token counts per provider and model, as the providers reported them, and
//! the user's own monthly limits. No message text and no conversation is
//! stored here.
//!
//! Counts are summed in quarter hours: every time zone starts its day on
//! one, so "today" stays right when the computer's time zone changes.

use rusqlite::{params, Connection, Row};
use serde::Serialize;

use crate::store::Store;
use crate::StoreError;

const BUCKET_SECS: i64 = 15 * 60;
/// Older counts are deleted.
pub const USAGE_MAX_AGE_DAYS: i64 = 400;
/// Days in [`UsageReport::days`], today included.
pub const USAGE_REPORT_DAYS: i64 = 30;
/// Largest monthly limit; beyond it a JSON number is no longer exact.
pub const MAX_MONTHLY_TOKENS: u64 = 1 << 53;

// Local midnight of today, this week's Monday and the first of the month.
// SQLite applies the computer's time zone.
const DAY: &str = "'start of day'";
const WEEK: &str = "'weekday 0', '-6 days', 'start of day'";
const MONTH: &str = "'start of month'";

/// One finished or stopped request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct UsageRecord {
    pub prompt_tokens: Option<u64>,
    pub completion_tokens: Option<u64>,
    pub cached_tokens: Option<u64>,
    pub reasoning_tokens: Option<u64>,
    pub cost_micros: Option<u64>,
}

/// Sums over some time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTotals {
    pub requests: u64,
    /// Requests whose token counts are unknown, for example because the
    /// reply was stopped. The sums are too low by these.
    pub uncounted: u64,
    pub prompt_tokens: u64,
    pub completion_tokens: u64,
    pub cached_tokens: u64,
    pub reasoning_tokens: u64,
    /// Reported cost in millionths of the provider's own unit; `None` if no
    /// request reported one.
    pub cost_micros: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelUsage {
    pub provider_id: String,
    pub model_id: String,
    #[serde(flatten)]
    pub totals: UsageTotals,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DayUsage {
    /// Local date, `YYYY-MM-DD`.
    pub date: String,
    pub provider_id: String,
    #[serde(flatten)]
    pub totals: UsageTotals,
}

/// The user's limit for one provider and what counts towards it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageLimit {
    pub provider_id: String,
    pub monthly_tokens: u64,
    /// Prompt and reply tokens since the first of the month.
    pub used_tokens: u64,
    /// When the count starts again, in milliseconds since the epoch.
    pub resets_at: i64,
}

impl UsageLimit {
    pub fn reached(&self) -> bool {
        self.used_tokens >= self.monthly_tokens
    }
}

/// Periods are local: the day, the week from Monday, the calendar month.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageReport {
    pub today: Vec<ModelUsage>,
    pub week: Vec<ModelUsage>,
    pub month: Vec<ModelUsage>,
    /// The last [`USAGE_REPORT_DAYS`] days per provider, oldest first; days
    /// without use are absent.
    pub days: Vec<DayUsage>,
    pub limits: Vec<UsageLimit>,
}

const SUMS: &str = "SUM(requests), SUM(uncounted), SUM(prompt_tokens), SUM(completion_tokens),
     SUM(cached_tokens), SUM(reasoning_tokens), SUM(cost_micros)";

fn count(n: i64) -> u64 {
    u64::try_from(n).unwrap_or_default()
}

fn totals(row: &Row<'_>, at: usize) -> rusqlite::Result<UsageTotals> {
    let n = |i: usize| row.get::<_, i64>(at + i).map(count);
    Ok(UsageTotals {
        requests: n(0)?,
        uncounted: n(1)?,
        prompt_tokens: n(2)?,
        completion_tokens: n(3)?,
        cached_tokens: n(4)?,
        reasoning_tokens: n(5)?,
        cost_micros: row.get::<_, Option<i64>>(at + 6)?.map(count),
    })
}

/// The start of a local period containing `now`, in unix seconds.
fn start_of(conn: &Connection, now: i64, period: &str) -> rusqlite::Result<i64> {
    conn.query_row(
        &format!(
            "SELECT CAST(strftime('%s', ?1, 'unixepoch', 'localtime', {period}, 'utc') AS INTEGER)"
        ),
        [now],
        |r| r.get(0),
    )
}

fn by_model(conn: &Connection, since: i64) -> rusqlite::Result<Vec<ModelUsage>> {
    conn.prepare_cached(&format!(
        "SELECT provider_id, model_id, {SUMS} FROM usage WHERE bucket >= ?1
         GROUP BY provider_id, model_id
         ORDER BY SUM(prompt_tokens) + SUM(completion_tokens) DESC, provider_id, model_id"
    ))?
    .query_map([since], |r| {
        Ok(ModelUsage {
            provider_id: r.get(0)?,
            model_id: r.get(1)?,
            totals: totals(r, 2)?,
        })
    })?
    .collect()
}

fn by_day(conn: &Connection, since: i64) -> rusqlite::Result<Vec<DayUsage>> {
    conn.prepare_cached(&format!(
        "SELECT date(bucket, 'unixepoch', 'localtime') AS day, provider_id, {SUMS}
         FROM usage WHERE bucket >= ?1 GROUP BY day, provider_id ORDER BY day, provider_id"
    ))?
    .query_map([since], |r| {
        Ok(DayUsage {
            date: r.get(0)?,
            provider_id: r.get(1)?,
            totals: totals(r, 2)?,
        })
    })?
    .collect()
}

fn limits(
    conn: &Connection,
    now: i64,
    provider_id: Option<&str>,
) -> rusqlite::Result<Vec<UsageLimit>> {
    let since = start_of(conn, now, MONTH)?;
    let resets_at = start_of(conn, now, &format!("{MONTH}, '+1 month'"))?;
    conn.prepare_cached(
        "SELECT l.provider_id, l.monthly_tokens,
                COALESCE((SELECT SUM(u.prompt_tokens + u.completion_tokens) FROM usage u
                          WHERE u.provider_id = l.provider_id AND u.bucket >= ?1), 0)
         FROM usage_limit l WHERE ?2 IS NULL OR l.provider_id = ?2 ORDER BY l.provider_id",
    )?
    .query_map(params![since, provider_id], |r| {
        Ok(UsageLimit {
            provider_id: r.get(0)?,
            monthly_tokens: count(r.get(1)?),
            used_tokens: count(r.get(2)?),
            resets_at: resets_at * 1000,
        })
    })?
    .collect()
}

impl Store {
    /// Adds one request to the counts at unix time `now`.
    pub fn record_usage(
        &self,
        provider_id: &str,
        model_id: &str,
        record: &UsageRecord,
        now: i64,
    ) -> Result<(), StoreError> {
        self.writable()?;
        // Far above any real count, and small enough that sums cannot overflow.
        let n = |v: Option<u64>| v.map(|v| i64::try_from(v.min(1 << 40)).unwrap_or_default());
        let uncounted = record.prompt_tokens.is_none() && record.completion_tokens.is_none();
        let conn = self.conn();
        conn.prepare_cached(
            "INSERT INTO usage (bucket, provider_id, model_id, requests, uncounted, prompt_tokens,
                                completion_tokens, cached_tokens, reasoning_tokens, cost_micros)
             VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (bucket, provider_id, model_id) DO UPDATE SET
                requests = requests + 1,
                uncounted = uncounted + excluded.uncounted,
                prompt_tokens = prompt_tokens + excluded.prompt_tokens,
                completion_tokens = completion_tokens + excluded.completion_tokens,
                cached_tokens = cached_tokens + excluded.cached_tokens,
                reasoning_tokens = reasoning_tokens + excluded.reasoning_tokens,
                cost_micros = CASE WHEN cost_micros IS NULL THEN excluded.cost_micros
                                   ELSE cost_micros + COALESCE(excluded.cost_micros, 0) END",
        )?
        .execute(params![
            now - now.rem_euclid(BUCKET_SECS),
            provider_id,
            model_id,
            uncounted,
            n(record.prompt_tokens).unwrap_or(0),
            n(record.completion_tokens).unwrap_or(0),
            n(record.cached_tokens).unwrap_or(0),
            n(record.reasoning_tokens).unwrap_or(0),
            n(record.cost_micros),
        ])?;
        conn.prepare_cached("DELETE FROM usage WHERE bucket < ?1")?
            .execute([now - USAGE_MAX_AGE_DAYS * 86_400])?;
        Ok(())
    }

    /// Everything the usage view needs, at unix time `now`.
    pub fn usage_report(&self, now: i64) -> Result<UsageReport, StoreError> {
        let conn = self.conn();
        let first_day = format!("{DAY}, '-{} days'", USAGE_REPORT_DAYS - 1);
        Ok(UsageReport {
            today: by_model(&conn, start_of(&conn, now, DAY)?)?,
            week: by_model(&conn, start_of(&conn, now, WEEK)?)?,
            month: by_model(&conn, start_of(&conn, now, MONTH)?)?,
            days: by_day(&conn, start_of(&conn, now, &first_day)?)?,
            limits: limits(&conn, now, None)?,
        })
    }

    /// The user's limit for one provider, if there is one.
    pub fn usage_limit(
        &self,
        provider_id: &str,
        now: i64,
    ) -> Result<Option<UsageLimit>, StoreError> {
        Ok(limits(&self.conn(), now, Some(provider_id))?.pop())
    }

    /// Sets or (with `None`) removes the monthly limit of a provider.
    pub fn set_usage_limit(
        &self,
        provider_id: &str,
        monthly_tokens: Option<u64>,
    ) -> Result<(), StoreError> {
        self.writable()?;
        let conn = self.conn();
        match monthly_tokens {
            Some(n) if !(1..=MAX_MONTHLY_TOKENS).contains(&n) => {
                return Err(StoreError::Invalid(format!(
                    "the monthly limit must be between 1 and {MAX_MONTHLY_TOKENS} tokens"
                )));
            }
            Some(n) => conn.execute(
                "INSERT INTO usage_limit (provider_id, monthly_tokens) VALUES (?1, ?2)
                 ON CONFLICT (provider_id) DO UPDATE SET monthly_tokens = excluded.monthly_tokens",
                params![provider_id, i64::try_from(n).unwrap_or(i64::MAX)],
            )?,
            None => conn.execute(
                "DELETE FROM usage_limit WHERE provider_id = ?1",
                [provider_id],
            )?,
        };
        Ok(())
    }

    /// Deletes all counts; the limits stay. Returns whether there were any.
    pub fn clear_usage(&self) -> Result<bool, StoreError> {
        self.writable()?;
        Ok(self.conn().execute("DELETE FROM usage", [])? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wednesday 2026-06-17 09:00 UTC, the same date from Los Angeles to
    /// Auckland.
    const NOW: i64 = 1_781_686_800;
    const DAY_SECS: i64 = 86_400;

    fn store() -> Store {
        Store::open_in_memory().store
    }

    fn tokens(prompt: u64, completion: u64) -> UsageRecord {
        UsageRecord {
            prompt_tokens: Some(prompt),
            completion_tokens: Some(completion),
            ..UsageRecord::default()
        }
    }

    fn rows(s: &Store) -> i64 {
        s.conn()
            .query_row("SELECT COUNT(*) FROM usage", [], |r| r.get(0))
            .unwrap()
    }

    fn prompt(rows: &[ModelUsage]) -> u64 {
        rows.iter().map(|r| r.totals.prompt_tokens).sum()
    }

    #[test]
    fn requests_add_up_per_model_and_period() {
        let s = store();
        for (days_ago, n) in [(0, 1), (0, 2), (2, 10), (10, 100), (28, 1000)] {
            let at = NOW - days_ago * DAY_SECS;
            s.record_usage("p", "a", &tokens(n, 5), at).unwrap();
        }
        s.record_usage("p", "b", &tokens(7, 0), NOW).unwrap();
        let r = s.usage_report(NOW).unwrap();
        assert_eq!(r.today.len(), 2);
        assert_eq!(r.today[0].model_id, "a");
        assert_eq!(r.today[0].totals.requests, 2);
        assert_eq!(r.today[0].totals.completion_tokens, 10);
        assert_eq!(prompt(&r.today), 10);
        assert_eq!(prompt(&r.week), 20);
        assert_eq!(prompt(&r.month), 120);
        let dates: Vec<_> = r.days.iter().map(|d| d.date.as_str()).collect();
        assert_eq!(
            dates,
            ["2026-05-20", "2026-06-07", "2026-06-15", "2026-06-17"]
        );
        assert_eq!(r.days[3].totals.prompt_tokens, 10);
    }

    #[test]
    fn a_week_starts_on_monday_also_on_a_sunday() {
        let s = store();
        let sunday = NOW + 4 * DAY_SECS;
        s.record_usage("p", "m", &tokens(1, 0), NOW - 2 * DAY_SECS)
            .unwrap();
        s.record_usage("p", "m", &tokens(10, 0), NOW - 3 * DAY_SECS)
            .unwrap();
        assert_eq!(prompt(&s.usage_report(sunday).unwrap().week), 1);
        let monday = sunday + DAY_SECS;
        assert!(s.usage_report(monday).unwrap().week.is_empty());
    }

    #[test]
    fn missing_counts_and_costs_are_marked() {
        let s = store();
        let report = || s.usage_report(NOW).unwrap().today.remove(0).totals;
        s.record_usage("p", "m", &UsageRecord::default(), NOW)
            .unwrap();
        s.record_usage("p", "m", &tokens(4, 2), NOW).unwrap();
        let t = report();
        assert_eq!((t.requests, t.uncounted, t.prompt_tokens), (2, 1, 4));
        assert_eq!(t.cost_micros, None);
        let mut paid = tokens(1, 1);
        paid.cost_micros = Some(30);
        s.record_usage("p", "m", &paid, NOW).unwrap();
        s.record_usage("p", "m", &tokens(1, 1), NOW).unwrap();
        assert_eq!(report().cost_micros, Some(30));
    }

    #[test]
    fn absurd_counts_cannot_break_the_sums() {
        let s = store();
        for _ in 0..3 {
            s.record_usage("p", "m", &tokens(u64::MAX, u64::MAX), NOW)
                .unwrap();
        }
        assert_eq!(prompt(&s.usage_report(NOW).unwrap().today), 3 << 40);
    }

    #[test]
    fn a_limit_counts_this_month_of_its_provider() {
        let s = store();
        s.set_usage_limit("p", Some(100)).unwrap();
        s.record_usage("p", "a", &tokens(50, 10), NOW).unwrap();
        s.record_usage("p", "b", &tokens(30, 9), NOW - 10 * DAY_SECS)
            .unwrap();
        s.record_usage("p", "a", &tokens(500, 0), NOW - 28 * DAY_SECS)
            .unwrap();
        s.record_usage("other", "a", &tokens(500, 0), NOW).unwrap();
        let limit = s.usage_limit("p", NOW).unwrap().unwrap();
        assert_eq!(limit.used_tokens, 99);
        assert!(!limit.reached());
        // The 1st of July, 13.5 days later in UTC.
        let days = (limit.resets_at / 1000 - NOW) / DAY_SECS;
        assert!((12..15).contains(&days), "{days}");
        s.record_usage("p", "a", &tokens(0, 1), NOW).unwrap();
        assert!(s.usage_limit("p", NOW).unwrap().unwrap().reached());
        // The new month starts at zero.
        let july = NOW + 20 * DAY_SECS;
        assert_eq!(s.usage_limit("p", july).unwrap().unwrap().used_tokens, 0);
        assert_eq!(s.usage_limit("other", NOW).unwrap(), None);
    }

    #[test]
    fn limits_can_change_and_go() {
        let s = store();
        assert!(s.set_usage_limit("p", Some(0)).is_err());
        assert!(s
            .set_usage_limit("p", Some(MAX_MONTHLY_TOKENS + 1))
            .is_err());
        s.set_usage_limit("p", Some(5)).unwrap();
        s.set_usage_limit("p", Some(MAX_MONTHLY_TOKENS)).unwrap();
        let limit = s.usage_limit("p", NOW).unwrap().unwrap();
        assert_eq!(limit.monthly_tokens, MAX_MONTHLY_TOKENS);
        s.set_usage_limit("p", None).unwrap();
        assert!(s.usage_report(NOW).unwrap().limits.is_empty());
    }

    #[test]
    fn old_counts_go_and_clearing_keeps_limits() {
        let s = store();
        s.set_usage_limit("p", Some(5)).unwrap();
        let old = NOW - (USAGE_MAX_AGE_DAYS + 1) * DAY_SECS;
        s.record_usage("p", "m", &tokens(1, 1), old).unwrap();
        assert_eq!(s.usage_report(old).unwrap().today.len(), 1);
        s.record_usage("p", "m", &tokens(1, 1), NOW).unwrap();
        assert_eq!(rows(&s), 1);
        assert!(s.clear_usage().unwrap());
        assert!(!s.clear_usage().unwrap());
        assert_eq!(rows(&s), 0);
        assert_eq!(s.usage_report(NOW).unwrap().limits.len(), 1);
    }
}
