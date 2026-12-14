//! Insights (RFC 0060, section 6): a project's totals over its last days,
//! by UTC day and agent, for a page's charts. Spend comes from the ledger,
//! as budgets count it (notional costs left out); runs and their times from
//! the runs; decisions from the proposals; tool calls, their failures and
//! the calls refused from the runs' tool calls (RFC 0061, section 10). The totals are added up here,
//! in SQL, so a page never reads every run to draw a month.
//!
//! What the totals mean is the reader's: this module writes no sentences.

use chrono::{DateTime, Duration, NaiveTime, Utc};
use serde::Serialize;
use tokio_postgres::GenericClient;

use crate::Error;

/// The most days a caller may ask for.
pub const MOST_DAYS: i64 = 90;

/// A project's totals from the start of `from` (UTC) to now.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Insights {
    /// The first day counted, `YYYY-MM-DD`.
    pub from: String,
    /// Today, the last day counted, `YYYY-MM-DD`.
    pub to: String,
    pub days: i64,
    pub spend: Vec<Spend>,
    pub runs: Vec<Runs>,
    pub run_times: Vec<RunTime>,
    pub decisions: Vec<Decisions>,
    pub tool_calls: Vec<ToolCalls>,
    pub refused_calls: Vec<RefusedCalls>,
}

/// What one agent spent in one day.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Spend {
    pub day: String,
    /// The agent's member id; empty for spend no agent is named on.
    pub agent_id: String,
    pub usd: f64,
}

/// How many of one agent's runs, asked for in one day, ended one way.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Runs {
    pub day: String,
    pub agent_id: String,
    /// The run's outcome, such as `done` or `failed`, or its status,
    /// `queued` or `running`, while it has not ended.
    pub outcome: String,
    pub count: i64,
}

/// How long one agent's runs took, from start to end, among the runs that
/// ended in the days counted.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RunTime {
    pub agent_id: String,
    pub runs: i64,
    pub median_seconds: f64,
    /// The time nine runs in ten took no longer than.
    pub p90_seconds: f64,
}

/// The proposals decided one way in one day: `approved`, `declined`, or
/// `expired` (counted on the day they expired).
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Decisions {
    pub day: String,
    pub status: String,
    pub count: i64,
    /// How long they waited for a person, the median.
    pub median_wait_seconds: f64,
    /// How many waited more than an hour.
    pub waited_over_an_hour: i64,
    /// How many waited more than a day (RFC 0061, section 10).
    pub waited_over_a_day: i64,
}

/// How many calls of one tool ran in one day, and how many of them failed.
/// A call the guardrails or a connection's limits refused did not run, and
/// is not counted here.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ToolCalls {
    pub day: String,
    pub tool: String,
    /// The connection a connector's tool is called through, the part of
    /// its name before the first full stop; empty for any other tool.
    pub connection: String,
    pub calls: i64,
    /// The calls that ran and answered an error: the service refused or
    /// failed, or could not be reached.
    pub failed: i64,
}

/// How many calls of one tool were refused in one day, and by what. A
/// budget refuses runs, not calls: those are among the runs, by outcome.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RefusedCalls {
    pub day: String,
    pub tool: String,
    /// As in [`ToolCalls`]: a connector's tool's connection, or empty.
    pub connection: String,
    /// `guardrail`, `connection_limits` (the project's limits on a
    /// connection's calls), or `outside_content` (a sending tool called
    /// unasked after the run read outside content).
    pub reason: String,
    /// The guardrail's rule; empty for the other reasons.
    pub rule: String,
    pub count: i64,
}

/// The project's totals over its last `days` days, today included.
pub async fn read<C: GenericClient>(
    c: &C,
    project_id: &str,
    days: i64,
    now: DateTime<Utc>,
) -> Result<Insights, Error> {
    if !(1..=MOST_DAYS).contains(&days) {
        return Err(Error::Invalid(format!(
            "days is from 1 to {MOST_DAYS}, not {days}"
        )));
    }
    // Midnight UTC at the start of the first day counted.
    let first = now.date_naive() - Duration::days(days - 1);
    let start = first.and_time(NaiveTime::MIN).and_utc();

    let spend = c
        .query(
            &format!(
                "SELECT {d}, coalesce(agent_id::text, ''), sum(cost_usd)::float8
                 FROM agent_runtime.ledger_entries
                 WHERE company_id = $1::text::uuid AND occurred_at >= $2 AND NOT notional
                 GROUP BY 1, 2 ORDER BY 1, 2",
                d = day("occurred_at")
            ),
            &[&project_id, &start],
        )
        .await?
        .iter()
        .map(|r| Spend {
            day: r.get(0),
            agent_id: r.get(1),
            usd: r.get(2),
        })
        .collect();

    let runs = c
        .query(
            &format!(
                "SELECT {d}, member_id::text, coalesce(outcome, status), count(*)
                 FROM agent_runtime.runs
                 WHERE project_id = $1::text::uuid AND created_at >= $2
                 GROUP BY 1, 2, 3 ORDER BY 1, 2, 3",
                d = day("created_at")
            ),
            &[&project_id, &start],
        )
        .await?
        .iter()
        .map(|r| Runs {
            day: r.get(0),
            agent_id: r.get(1),
            outcome: r.get(2),
            count: r.get(3),
        })
        .collect();

    // `percentile_cont` interpolates between the two runs either side, as
    // a median of an even count is the mean of the middle two.
    let run_times = c
        .query(
            "SELECT member_id::text, count(*),
                    percentile_cont(0.5) WITHIN GROUP (ORDER BY seconds),
                    percentile_cont(0.9) WITHIN GROUP (ORDER BY seconds)
             FROM (SELECT member_id, extract(epoch FROM ended_at - started_at)::float8 AS seconds
                   FROM agent_runtime.runs
                   WHERE project_id = $1::text::uuid AND status = 'ended'
                     AND started_at IS NOT NULL AND ended_at >= $2) AS ended
             GROUP BY 1 ORDER BY 1",
            &[&project_id, &start],
        )
        .await?
        .iter()
        .map(|r| RunTime {
            agent_id: r.get(0),
            runs: r.get(1),
            median_seconds: r.get(2),
            p90_seconds: r.get(3),
        })
        .collect();

    // An expired proposal has no decision time: it ended when it expired.
    let decisions = c
        .query(
            &format!(
                "SELECT {d}, status, count(*),
                        percentile_cont(0.5) WITHIN GROUP (ORDER BY wait),
                        count(*) FILTER (WHERE wait > 3600),
                        count(*) FILTER (WHERE wait > 86400)
                 FROM (SELECT status, coalesce(decided_at, expires_at) AS ended,
                              extract(epoch FROM coalesce(decided_at, expires_at) - created_at)::float8 AS wait
                       FROM agent_runtime.proposals
                       WHERE project_id = $1::text::uuid AND status <> 'pending') AS decided
                 WHERE ended >= $2 AND ended <= $3
                 GROUP BY 1, 2 ORDER BY 1, 2",
                d = day("ended")
            ),
            &[&project_id, &start, &now],
        )
        .await?
        .iter()
        .map(|r| Decisions {
            day: r.get(0),
            status: r.get(1),
            count: r.get(2),
            median_wait_seconds: r.get(3),
            waited_over_an_hour: r.get(4),
            waited_over_a_day: r.get(5),
        })
        .collect();

    // A call that ran has no refusal; one that failed kept no result.
    let tool_calls = c
        .query(
            &format!(
                "SELECT {d}, c.tool,
                        CASE WHEN t.kind = 'connector' THEN split_part(c.tool, '.', 1) ELSE '' END,
                        count(*), count(*) FILTER (WHERE c.result IS NULL)
                 FROM agent_runtime.tool_calls c
                 LEFT JOIN agent_runtime.tools t ON t.project_id = c.project_id AND t.name = c.tool
                 WHERE c.project_id = $1::text::uuid AND c.created_at >= $2 AND c.refused_by IS NULL
                 GROUP BY 1, 2, 3 ORDER BY 1, 2",
                d = day("c.created_at")
            ),
            &[&project_id, &start],
        )
        .await?
        .iter()
        .map(|r| ToolCalls {
            day: r.get(0),
            tool: r.get(1),
            connection: r.get(2),
            calls: r.get(3),
            failed: r.get(4),
        })
        .collect();

    let refused_calls = c
        .query(
            &format!(
                "SELECT {d}, c.tool,
                        CASE WHEN t.kind = 'connector' THEN split_part(c.tool, '.', 1) ELSE '' END,
                        CASE c.refused_by WHEN $3 THEN 'connection_limits'
                                          WHEN $4 THEN 'outside_content' ELSE 'guardrail' END,
                        CASE WHEN c.refused_by IN ($3, $4) THEN '' ELSE c.refused_by END,
                        count(*)
                 FROM agent_runtime.tool_calls c
                 LEFT JOIN agent_runtime.tools t ON t.project_id = c.project_id AND t.name = c.tool
                 WHERE c.project_id = $1::text::uuid AND c.created_at >= $2 AND c.refused_by IS NOT NULL
                 GROUP BY 1, 2, 3, 4, 5 ORDER BY 1, 2, 4, 5",
                d = day("c.created_at")
            ),
            &[
                &project_id,
                &start,
                &crate::gateway::LIMITS_RULE,
                &crate::gateway::SEND_AFTER_OUTSIDE_RULE,
            ],
        )
        .await?
        .iter()
        .map(|r| RefusedCalls {
            day: r.get(0),
            tool: r.get(1),
            connection: r.get(2),
            reason: r.get(3),
            rule: r.get(4),
            count: r.get(5),
        })
        .collect();

    Ok(Insights {
        from: first.format("%Y-%m-%d").to_string(),
        to: now.date_naive().format("%Y-%m-%d").to_string(),
        days,
        spend,
        runs,
        run_times,
        decisions,
        tool_calls,
        refused_calls,
    })
}

/// The UTC day of a column, written `YYYY-MM-DD` the same way for every
/// table read here.
fn day(column: &str) -> String {
    format!("to_char(date_trunc('day', {column} AT TIME ZONE 'UTC'), 'YYYY-MM-DD')")
}
