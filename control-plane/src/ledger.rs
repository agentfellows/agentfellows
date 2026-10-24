//! The ledger: one row per metered model reply, copied from the agent
//! session's record. It is append-only, and unique per run and event, so
//! copying an event twice records it once. Spend is read back by company,
//! by group (an agent's department or team), by agent and by period, in
//! UTC.
//!
//! The rows live in the application's table `ledger_entries`, whose
//! definition is in the README.

use chrono::{DateTime, Datelike, Utc};
use serde::Serialize;
use tokio_postgres::GenericClient;

use crate::Error;

/// One metered model reply. `department_id` is the group the agent
/// belongs to, so spend can be capped per group; empty when it has none.
pub struct Entry {
    pub company_id: String,
    pub session_id: String,
    pub seq: i64,
    pub run_id: String,
    pub agent_id: String,
    pub department_id: String,
    pub model: String,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub cost_usd: f64,
    pub notional: bool,
    pub price_unknown: bool,
    pub occurred_at: DateTime<Utc>,
}

/// Appends an entry, and reports whether it was new.
pub async fn record<C: GenericClient>(tx: &C, e: &Entry) -> Result<bool, Error> {
    // Money is `numeric` in the database; it goes in through float8.
    let n = tx
        .execute(
            "INSERT INTO ledger_entries
                 (company_id, session_id, seq, run_id, agent_id, department_id, model, input_tokens, output_tokens,
                  cache_read_tokens, cache_write_tokens, cost_usd, notional, price_unknown, occurred_at)
             VALUES ($1::text::uuid, $2, $3, $4::text::uuid, $5::text::uuid, NULLIF($6, '')::uuid, $7, $8, $9, $10, $11,
                     $12::float8, $13, $14, $15)
             ON CONFLICT (run_id, seq) DO NOTHING",
            &[
                &e.company_id, &e.session_id, &e.seq, &e.run_id, &e.agent_id, &e.department_id, &e.model,
                &e.input_tokens, &e.output_tokens, &e.cache_read_tokens, &e.cache_write_tokens, &e.cost_usd,
                &e.notional, &e.price_unknown, &e.occurred_at,
            ],
        )
        .await?;
    Ok(n == 1)
}

/// Midnight UTC on the day of `now`.
pub fn start_of_day(now: DateTime<Utc>) -> DateTime<Utc> {
    now.date_naive()
        .and_hms_opt(0, 0, 0)
        .expect("midnight exists")
        .and_utc()
}

/// Midnight UTC on the Monday of `now`'s week.
pub fn start_of_week(now: DateTime<Utc>) -> DateTime<Utc> {
    let monday = now.date_naive().week(chrono::Weekday::Mon).first_day();
    monday
        .and_hms_opt(0, 0, 0)
        .expect("midnight exists")
        .and_utc()
}

/// Midnight UTC on the first day of `now`'s month.
pub fn start_of_month(now: DateTime<Utc>) -> DateTime<Utc> {
    now.date_naive()
        .with_day(1)
        .expect("every month has a first day")
        .and_hms_opt(0, 0, 0)
        .expect("midnight exists")
        .and_utc()
}

/// What the company has spent this month in UTC, or one of its groups
/// when `department_id` is given.
pub async fn spent_this_month<C: GenericClient>(
    c: &C,
    company_id: &str,
    department_id: Option<&str>,
    now: DateTime<Utc>,
) -> Result<f64, Error> {
    let row = c
        .query_one(
            "SELECT COALESCE(SUM(cost_usd), 0)::float8 FROM ledger_entries
             WHERE company_id = $1::text::uuid
               AND ($2::text IS NULL OR department_id = $2::text::uuid)
               AND occurred_at >= $3 AND NOT notional",
            &[&company_id, &department_id, &start_of_month(now)],
        )
        .await?;
    Ok(row.get(0))
}

/// What the company spent from `from` until `until`, not counting `until`.
pub async fn spent_between<C: GenericClient>(
    c: &C,
    company_id: &str,
    from: DateTime<Utc>,
    until: DateTime<Utc>,
) -> Result<f64, Error> {
    let row = c
        .query_one(
            "SELECT COALESCE(SUM(cost_usd), 0)::float8 FROM ledger_entries
             WHERE company_id = $1::text::uuid
               AND occurred_at >= $2 AND occurred_at < $3 AND NOT notional",
            &[&company_id, &from, &until],
        )
        .await?;
    Ok(row.get(0))
}

/// What an agent has spent since midnight UTC.
pub async fn spent_today<C: GenericClient>(
    c: &C,
    agent_id: &str,
    now: DateTime<Utc>,
) -> Result<f64, Error> {
    let row = c
        .query_one(
            "SELECT COALESCE(SUM(cost_usd), 0)::float8 FROM ledger_entries
             WHERE agent_id = $1::text::uuid AND occurred_at >= $2 AND NOT notional",
            &[&agent_id, &start_of_day(now)],
        )
        .await?;
    Ok(row.get(0))
}

/// Spend over some set of entries.
#[derive(Clone, Debug, Default, Serialize)]
pub struct Totals {
    pub replies: i64,
    pub tokens: i64,
    pub cost_usd: f64,
}

/// An agent's spend, in all and today.
pub async fn agent_totals<C: GenericClient>(
    c: &C,
    agent_id: &str,
    now: DateTime<Utc>,
) -> Result<(Totals, Totals), Error> {
    let row = c
        .query_one(
            "SELECT
                 COUNT(*), COALESCE(SUM(input_tokens + output_tokens + cache_write_tokens), 0)::int8,
                 COALESCE(SUM(cost_usd), 0)::float8,
                 COUNT(*) FILTER (WHERE occurred_at >= $2),
                 COALESCE(SUM(input_tokens + output_tokens + cache_write_tokens) FILTER (WHERE occurred_at >= $2), 0)::int8,
                 COALESCE(SUM(cost_usd) FILTER (WHERE occurred_at >= $2), 0)::float8
             FROM ledger_entries WHERE agent_id = $1::text::uuid",
            &[&agent_id, &start_of_day(now)],
        )
        .await?;
    let all = Totals {
        replies: row.get(0),
        tokens: row.get(1),
        cost_usd: row.get(2),
    };
    let today = Totals {
        replies: row.get(3),
        tokens: row.get(4),
        cost_usd: row.get(5),
    };
    Ok((all, today))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn a_month_starts_on_the_first_at_midnight_utc() {
        let late = Utc.with_ymd_and_hms(2026, 10, 31, 23, 59, 59).unwrap();
        let first = Utc.with_ymd_and_hms(2026, 10, 1, 0, 0, 0).unwrap();
        assert_eq!(start_of_month(late), first);
        assert_eq!(start_of_month(first), first);
        let next = Utc.with_ymd_and_hms(2026, 11, 1, 0, 0, 0).unwrap();
        assert_eq!(start_of_month(next), next);
    }

    #[test]
    fn a_week_starts_on_monday_at_midnight_utc() {
        let sunday = Utc.with_ymd_and_hms(2026, 10, 18, 23, 59, 0).unwrap();
        let monday = Utc.with_ymd_and_hms(2026, 10, 12, 0, 0, 0).unwrap();
        assert_eq!(start_of_week(sunday), monday);
        assert_eq!(start_of_week(monday), monday);
        let next = Utc.with_ymd_and_hms(2026, 10, 19, 0, 0, 1).unwrap();
        assert_eq!(start_of_week(next), monday + chrono::Duration::days(7));
    }
}
