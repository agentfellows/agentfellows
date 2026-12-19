//! Wakes: requests for an agent to run.

use std::time::Duration;

use serde_json::Value;
use tokio_postgres::GenericClient;

use crate::Error;
use crate::hooks::kill_point;
use crate::runtime::WAKE_CHANNEL;

/// A request for a shift for an agent.
///
/// Build one with [`Wake::new`] and, if needed, [`Wake::reason`],
/// [`Wake::key`] and [`Wake::lane`]:
///
/// ```
/// use agent_shift::Wake;
/// let wake = Wake::new("support-1", "ticket")
///     .reason(serde_json::json!({ "ticket": 812 }))
///     .key("ticket-812")
///     .lane("ticket:812");
/// ```
#[derive(Clone, Debug)]
pub struct Wake {
    /// The agent to wake, an identifier the application chooses.
    pub agent: String,
    /// Where the wake came from, such as "ticket" or "schedule".
    pub source: String,
    /// Any JSON the shift should see. Stored and passed on, never interpreted.
    pub reason: Value,
    /// If set, a second wake for the agent with the same key is ignored.
    pub key: Option<String>,
    /// The piece of the agent's work the wake belongs to, such as one
    /// conversation (`chat:42`). Each lane has at most one shift at a time,
    /// and wakes on one lane merge into its next shift; an agent's lanes run
    /// side by side. Empty, the default, is the agent's own lane: an
    /// application that names no lane runs one shift per agent.
    pub lane: String,
    /// The limits the lane's shifts fall under, beside the agent's own
    /// (`agent:<agent>`), such as `model:local` or `group:billing`: a shift
    /// starts only when each has a free place ([`crate::Runtime::set_limit`]).
    /// Empty keeps what the lane had, so a signal or a timer, which names
    /// none, runs under the limits the application last gave the lane.
    pub limits: Vec<String>,
    /// How urgent the lane is: among lanes due, a higher number starts
    /// first; within one, the lane that has waited longest. `None` keeps
    /// what the lane had; a new lane starts at 0.
    pub priority: Option<i16>,
}

impl Wake {
    pub fn new(agent: &str, source: &str) -> Wake {
        Wake {
            agent: agent.to_string(),
            source: source.to_string(),
            reason: Value::Null,
            key: None,
            lane: String::new(),
            limits: Vec::new(),
            priority: None,
        }
    }

    /// Sets the reason. Methods that take `self` and return it let a wake be
    /// built in one expression.
    pub fn reason(mut self, reason: Value) -> Wake {
        self.reason = reason;
        self
    }

    /// Sets the key that makes the wake idempotent.
    pub fn key(mut self, key: &str) -> Wake {
        self.key = Some(key.to_string());
        self
    }

    /// Sets the lane the wake belongs to.
    pub fn lane(mut self, lane: &str) -> Wake {
        self.lane = lane.to_string();
        self
    }

    /// Sets the limits the lane's shifts fall under, beside the agent's own.
    pub fn limits(mut self, keys: &[&str]) -> Wake {
        self.limits = keys.iter().map(|k| k.to_string()).collect();
        self
    }

    /// Sets the lane's priority: higher starts first.
    pub fn priority(mut self, priority: i16) -> Wake {
        self.priority = Some(priority);
        self
    }
}

/// How wakes on one lane are merged into one shift.
#[derive(Clone, Copy, Debug)]
pub struct Merge {
    /// How long to wait after a lane's latest wake before starting its shift.
    pub window: Duration,
    /// The latest a shift can start after the lane's first unanswered wake.
    pub limit: Duration,
}

/// Records a wake through `client`, which may be the application's own
/// transaction: the wake then exists if and only if that transaction
/// commits. Returns `false`, writing nothing, if the agent already has a
/// wake with the same key.
///
/// `client` is anything that can run a query: a connection or a transaction.
/// That is what the `GenericClient` bound says.
pub async fn wake<C: GenericClient>(client: &C, merge: &Merge, wake: &Wake) -> Result<bool, Error> {
    if wake.agent.is_empty() {
        return Err(Error::Invalid("a wake needs an agent".into()));
    }
    if wake.source.is_empty() {
        return Err(Error::Invalid("a wake needs a source".into()));
    }
    if wake.limits.iter().any(|k| k.is_empty()) {
        return Err(Error::Invalid("a limit's key cannot be empty".into()));
    }
    client
        .execute(
            "INSERT INTO agent_shift.agents (id) VALUES ($1) ON CONFLICT (id) DO NOTHING",
            &[&wake.agent],
        )
        .await?;
    let inserted = client
        .execute(
            "INSERT INTO agent_shift.wakes (agent, source, reason, dedup_key, lane) VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (agent, dedup_key) WHERE dedup_key IS NOT NULL DO NOTHING",
            &[&wake.agent, &wake.source, &wake.reason, &wake.key, &wake.lane],
        )
        .await?;
    kill_point("after-wake-insert");
    if inserted == 0 {
        return Ok(false);
    }
    due_lane(client, &wake.agent, &wake.lane, merge).await?;
    if !wake.limits.is_empty() || wake.priority.is_some() {
        client
            .execute(
                "UPDATE agent_shift.lanes SET
                     limits = CASE WHEN cardinality($3::text[]) > 0 THEN $3 ELSE limits END,
                     priority = coalesce($4, priority)
                 WHERE agent = $1 AND lane = $2",
                &[&wake.agent, &wake.lane, &wake.limits, &wake.priority],
            )
            .await?;
    }
    // Tells waiting workers when this transaction commits; nothing if it
    // rolls back. Only the agent's name is sent: any role that can connect
    // may listen.
    notify(client, &wake.agent).await?;
    Ok(true)
}

/// Tells waiting workers, when the transaction commits, that something
/// changed for `what` (an agent, or a limit key), so they look again at when
/// to wake. Only that name is sent: any role that can connect may listen.
pub(crate) async fn notify<C: GenericClient>(client: &C, what: &str) -> Result<(), Error> {
    client
        .execute("SELECT pg_notify($1, $2)", &[&WAKE_CHANNEL, &what])
        .await?;
    Ok(())
}

/// Makes a lane due after a wake: `merge.window` after this wake, and no
/// later than `merge.limit` after the lane's first unanswered one.
pub(crate) async fn due_lane<C: GenericClient>(
    client: &C,
    agent: &str,
    lane: &str,
    merge: &Merge,
) -> Result<(), Error> {
    // In DO UPDATE, `lanes.` is the row as it was and `excluded.` the row
    // this INSERT proposed: pending_since stays if the lane already had an
    // unanswered wake.
    client
        .execute(
            "INSERT INTO agent_shift.lanes AS lanes (agent, lane, pending_since, due_at)
             VALUES ($1, $2, clock_timestamp(),
                     clock_timestamp() + least($3::bigint, $4::bigint) * interval '1 millisecond')
             ON CONFLICT (agent, lane) DO UPDATE SET
                 pending_since = coalesce(lanes.pending_since, excluded.pending_since),
                 due_at = least(coalesce(lanes.pending_since, clock_timestamp()) + $3::bigint * interval '1 millisecond',
                                clock_timestamp() + $4::bigint * interval '1 millisecond')",
            &[&agent, &lane, &millis(merge.limit), &millis(merge.window)],
        )
        .await?;
    Ok(())
}

/// A duration in whole milliseconds, as SQL interval arithmetic takes it.
pub(crate) fn millis(d: Duration) -> i64 {
    d.as_millis() as i64
}
