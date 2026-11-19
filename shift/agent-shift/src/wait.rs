//! Waits and signals (T9 and T10 of RFC 0002).
//!
//! A shift that ends with [`crate::Outcome::WaitForSignal`] leaves an open
//! wait. A signal with the wait's key closes it and wakes the agent. A signal
//! that comes first is kept in `signals` until a wait with its key takes it.
//!
//! Both sides first take a transaction-scoped advisory lock on the key, so a
//! signal and a wait for the same key are never written at the same moment.
//! Without it, a signal could find no wait while the wait's transaction
//! finds no signal, and the signal would sit unseen.

use serde_json::{Value, json};
use tokio_postgres::Transaction;

use crate::Error;
use crate::hooks::kill_point;
use crate::wake::{Merge, Wake, wake};

/// What became of a signal.
#[derive(Clone, Debug, PartialEq)]
pub enum Delivery {
    /// A wait had the key: it is closed, and this agent is woken.
    Delivered { agent: String },
    /// No wait had the key: the signal is kept for the next wait that does.
    Stored,
    /// No wait had the key, and a signal for it was already kept. This one
    /// is ignored, so sending a signal twice is harmless.
    AlreadyStored,
}

/// Sends a signal through `tx`, which may be the application's own
/// transaction: the signal then counts if and only if that transaction
/// commits. To send one in a transaction of its own, use
/// [`crate::Runtime::signal`].
///
/// A key names one wait. A signal for a key whose wait was already signalled
/// is kept for the next wait with that key.
pub async fn signal(
    tx: &Transaction<'_>,
    merge: &Merge,
    key: &str,
    payload: &Value,
) -> Result<Delivery, Error> {
    if key.is_empty() {
        return Err(Error::Invalid("a signal needs a key".into()));
    }
    lock_key(tx, key).await?;
    let closed = tx
        .query_opt(
            "UPDATE agent_shift.waits SET status = 'signalled', ended_at = clock_timestamp()
             WHERE key = $1 AND status = 'open'
             RETURNING id, agent, lane",
            &[&key],
        )
        .await?;
    let delivery = match closed {
        Some(row) => {
            let (agent, lane): (String, String) = (row.get(1), row.get(2));
            wake_for_signal(tx, merge, row.get(0), &agent, &lane, key, payload).await?;
            Delivery::Delivered { agent }
        }
        None => {
            let stored = tx
                .execute(
                    "INSERT INTO agent_shift.signals (key, payload) VALUES ($1, $2)
                     ON CONFLICT (key) DO NOTHING",
                    &[&key, payload],
                )
                .await?;
            if stored == 1 {
                Delivery::Stored
            } else {
                Delivery::AlreadyStored
            }
        }
    };
    kill_point("after-signal");
    Ok(delivery)
}

/// Opens a wait for a shift that is ending (T9), in the transaction that
/// ends it, and takes a signal already kept for its key. The signal wakes
/// the shift's own lane. Returns `false`, writing nothing, if another agent
/// already waits on the key.
pub(crate) async fn open(
    tx: &Transaction<'_>,
    merge: &Merge,
    agent: &str,
    lane: &str,
    shift_id: &str,
    key: &str,
    timeout_ms: Option<i64>,
) -> Result<bool, Error> {
    lock_key(tx, key).await?;
    // The WHERE of DO UPDATE makes a conflict with another agent's open wait
    // write nothing and return no row.
    let Some(row) = tx
        .query_opt(
            "INSERT INTO agent_shift.waits (key, agent, shift_id, timeout_at, lane)
             VALUES ($1, $2, $3, clock_timestamp() + $4::bigint * interval '1 millisecond', $5)
             ON CONFLICT (key) WHERE status = 'open'
             DO UPDATE SET shift_id = excluded.shift_id, timeout_at = excluded.timeout_at, lane = excluded.lane
                 WHERE waits.agent = excluded.agent
             RETURNING id",
            &[&key, &agent, &shift_id, &timeout_ms, &lane],
        )
        .await?
    else {
        return Ok(false);
    };
    let id: i64 = row.get(0);
    if let Some(kept) = tx
        .query_opt(
            "DELETE FROM agent_shift.signals WHERE key = $1 RETURNING payload",
            &[&key],
        )
        .await?
    {
        tx.execute(
            "UPDATE agent_shift.waits SET status = 'signalled', ended_at = clock_timestamp() WHERE id = $1",
            &[&id],
        )
        .await?;
        let payload: Value = kept.get(0);
        wake_for_signal(tx, merge, id, agent, lane, key, &payload).await?;
    }
    Ok(true)
}

async fn wake_for_signal(
    tx: &Transaction<'_>,
    merge: &Merge,
    wait_id: i64,
    agent: &str,
    lane: &str,
    key: &str,
    payload: &Value,
) -> Result<(), Error> {
    let w = Wake::new(agent, "signal")
        .reason(json!({ "wait": key, "payload": payload }))
        .key(&format!("wait:{wait_id}"))
        .lane(lane);
    wake(tx, merge, &w).await?;
    Ok(())
}

/// Serialises signals and waits for one key until the transaction ends.
async fn lock_key(tx: &Transaction<'_>, key: &str) -> Result<(), Error> {
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('agent-shift wait ' || $1))",
        &[&key],
    )
    .await?;
    Ok(())
}
