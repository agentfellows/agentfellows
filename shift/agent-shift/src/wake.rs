//! Wakes: requests for an agent to run.

use std::time::Duration;

use serde_json::Value;
use tokio_postgres::GenericClient;

use crate::Error;
use crate::hooks::kill_point;

/// A request for a shift for an agent.
///
/// Build one with [`Wake::new`] and, if needed, [`Wake::reason`] and
/// [`Wake::key`]:
///
/// ```
/// use agent_shift::Wake;
/// let wake = Wake::new("support-1", "ticket")
///     .reason(serde_json::json!({ "ticket": 812 }))
///     .key("ticket-812");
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
}

impl Wake {
    pub fn new(agent: &str, source: &str) -> Wake {
        Wake {
            agent: agent.to_string(),
            source: source.to_string(),
            reason: Value::Null,
            key: None,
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
}

/// How wakes for one agent are merged into one shift.
#[derive(Clone, Copy, Debug)]
pub struct Merge {
    /// How long to wait after an agent's latest wake before starting its shift.
    pub window: Duration,
    /// The latest a shift can start after the agent's first unanswered wake.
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
    client
        .execute(
            "INSERT INTO agent_shift.agents (id) VALUES ($1) ON CONFLICT (id) DO NOTHING",
            &[&wake.agent],
        )
        .await?;
    let inserted = client
        .execute(
            "INSERT INTO agent_shift.wakes (agent, source, reason, dedup_key) VALUES ($1, $2, $3, $4)
             ON CONFLICT (agent, dedup_key) WHERE dedup_key IS NOT NULL DO NOTHING",
            &[&wake.agent, &wake.source, &wake.reason, &wake.key],
        )
        .await?;
    kill_point("after-wake-insert");
    if inserted == 0 {
        return Ok(false);
    }
    // On the right-hand side of SET, a column has its old value: here,
    // pending_since is NULL if this is the agent's first unanswered wake.
    client
        .execute(
            "UPDATE agent_shift.agents SET
                 pending_since = coalesce(pending_since, clock_timestamp()),
                 due_at = least(coalesce(pending_since, clock_timestamp()) + $2::bigint * interval '1 millisecond',
                                clock_timestamp() + $3::bigint * interval '1 millisecond')
             WHERE id = $1",
            &[&wake.agent, &millis(merge.limit), &millis(merge.window)],
        )
        .await?;
    // Tells waiting workers when this transaction commits; nothing if it
    // rolls back. Only the agent's name is sent: any role that can connect
    // may listen.
    client
        .execute("SELECT pg_notify('agent_shift', $1)", &[&wake.agent])
        .await?;
    Ok(true)
}

/// A duration in whole milliseconds, as SQL interval arithmetic takes it.
pub(crate) fn millis(d: Duration) -> i64 {
    d.as_millis() as i64
}
