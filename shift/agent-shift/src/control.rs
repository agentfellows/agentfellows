//! Control (T12 and T13 of RFC 0002) and the records, read back.
//!
//! Pausing an agent keeps its wakes and starts no shift for it; resuming
//! starts one shift answering all of them. Cancelling a running shift ends it
//! at once in the record, and the worker running it stops its executor.

use std::time::SystemTime;

use serde_json::Value;
use tokio_postgres::{Row, Transaction};

use crate::limits::agent_key;
use crate::runtime::{CANCEL_CHANNEL, lock_claim};
use crate::wake::notify;
use crate::{Error, Executor, Gate, Runtime};

/// Where a shift is in its life (RFC 0002's states).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    /// Claimed, and with the gate or the executor now.
    Running,
    Done,
    Failed,
    /// The gate refused it.
    Refused,
    /// The gate put it off; its wakes went to the agent's next shift.
    Deferred,
    /// Ended waiting for a signal or a time.
    Waiting,
    Cancelled,
}

/// What the gate said about a shift.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GateAnswer {
    Allow,
    Refuse,
    /// Try again at a time.
    Retry,
    /// The gate returned an error.
    Error,
}

/// One shift, as recorded.
#[derive(Clone, Debug)]
pub struct ShiftRecord {
    pub key: String,
    pub agent: String,
    /// The lane it ran on: empty for the agent's own.
    pub lane: String,
    /// The limits it held a place in while it ran (RFC 0003).
    pub limits: Vec<String>,
    pub status: Status,
    pub attempt: i32,
    /// `None` until the gate has answered.
    pub gate: Option<GateAnswer>,
    pub gate_reason: Option<String>,
    /// What the executor returned, or why the shift failed, waited or was
    /// cancelled.
    pub outcome: Option<Value>,
    /// The key of the wait it ended in, if any.
    pub wait_key: Option<String>,
    pub started_at: SystemTime,
    pub ended_at: Option<SystemTime>,
    /// The wakes this shift answered, oldest first. A deferred shift's wakes
    /// moved on to the agent's next shift, so it shows none.
    pub wakes: Vec<WakeRecord>,
}

/// One wake, as recorded.
#[derive(Clone, Debug)]
pub struct WakeRecord {
    pub id: i64,
    pub source: String,
    pub reason: Value,
    pub key: Option<String>,
    pub created_at: SystemTime,
    /// The key of the shift that answered it, `None` while it waits.
    pub shift: Option<String>,
    /// The lane it was for: empty for the agent's own.
    pub lane: String,
}

/// One lane of an agent's work, as agent-shift sees it.
#[derive(Clone, Debug)]
pub struct LaneRecord {
    /// Empty for the agent's own lane.
    pub lane: String,
    /// When its next shift may start, if it has wakes waiting.
    pub due_at: Option<SystemTime>,
    pub priority: i16,
    /// The limits its shifts fall under, beside the agent's own.
    pub limits: Vec<String>,
    /// Why a due lane has not started: the limit that is full, with how
    /// many hold a place in it, such as `agent:support-1 3 of 3`.
    pub waiting_for: Option<String>,
    /// The key of its running shift, if one is running.
    pub running: Option<String>,
}

/// One agent, as agent-shift sees it.
#[derive(Clone, Debug)]
pub struct AgentRecord {
    pub id: String,
    pub paused: bool,
    pub paused_reason: Option<String>,
    /// When its next shift may start, on whichever lane is due first, if
    /// it has wakes waiting.
    pub due_at: Option<SystemTime>,
    /// How many of its wakes no shift has answered yet.
    pub unanswered: i64,
    /// The keys of its running shifts, one at most per lane, oldest first.
    pub running: Vec<String>,
}

/// Removes an agent and everything kept of it, in the application's own
/// transaction: its wakes with their reasons, its shifts with their
/// outcomes, its waits, timers, schedules and lanes, and the limit under
/// its own key. For an agent the application deletes for good; nothing
/// brings the records back. Returns `false`, removing nothing, while a
/// shift of the agent is running: cancel it, or let it end, and ask again.
///
/// No shift of any agent starts until the transaction ends, so call this
/// last and commit soon. A wake or a timer set for the agent afterwards
/// makes it anew: the application refuses those itself. A signal nobody
/// waited for names no agent, and stays until its key is waited for.
pub async fn forget_agent(tx: &Transaction<'_>, agent: &str) -> Result<bool, Error> {
    // With the claim lock no shift starts and no timer fires; with the
    // agent's row locked, a wake being written is waited for and a later
    // one waits.
    lock_claim(tx).await?;
    tx.execute(
        "SELECT 1 FROM agent_shift.agents WHERE id = $1 FOR UPDATE",
        &[&agent],
    )
    .await?;
    let running: bool = tx
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM agent_shift.shifts
                            WHERE agent = $1 AND status = 'running')",
            &[&agent],
        )
        .await?
        .get(0);
    if running {
        return Ok(false);
    }
    // In this order: each table refers to those after it.
    for table in ["wakes", "waits", "shifts", "timers", "schedules", "lanes"] {
        tx.execute(
            &format!("DELETE FROM agent_shift.{table} WHERE agent = $1"),
            &[&agent],
        )
        .await?;
    }
    tx.execute("DELETE FROM agent_shift.agents WHERE id = $1", &[&agent])
        .await?;
    tx.execute(
        "DELETE FROM agent_shift.limits WHERE key = $1",
        &[&agent_key(agent)],
    )
    .await?;
    Ok(true)
}

impl<G: Gate, E: Executor> Runtime<G, E> {
    /// Pauses an agent (T13). Its wakes, timers and schedules keep arriving
    /// and are kept, but no shift starts for it until it is resumed. A shift
    /// already running carries on; to stop it, [`Runtime::cancel`] it.
    pub async fn pause(&self, agent: &str, reason: &str) -> Result<(), Error> {
        if agent.is_empty() {
            return Err(Error::Invalid("pause needs an agent".into()));
        }
        let conn = self.inner.pool.get().await?;
        conn.execute(
            "INSERT INTO agent_shift.agents (id, paused, paused_reason) VALUES ($1, true, $2)
             ON CONFLICT (id) DO UPDATE SET paused = true, paused_reason = excluded.paused_reason",
            &[&agent, &reason],
        )
        .await?;
        Ok(())
    }

    /// Resumes a paused agent (T13). If wakes arrived while it was paused,
    /// the next shift of each lane they are on is due at once and answers
    /// all of them. Returns whether it was paused.
    pub async fn resume(&self, agent: &str) -> Result<bool, Error> {
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        let n = tx
            .execute(
                "UPDATE agent_shift.agents SET paused = false, paused_reason = NULL
                 WHERE id = $1 AND paused",
                &[&agent],
            )
            .await?;
        if n == 1 {
            tx.execute(
                "UPDATE agent_shift.lanes SET due_at = clock_timestamp()
                 WHERE agent = $1 AND pending_since IS NOT NULL",
                &[&agent],
            )
            .await?;
        }
        notify(&*tx, agent).await?;
        tx.commit().await?;
        Ok(n == 1)
    }

    /// Makes these agents' next shifts due at once, if they have wakes
    /// waiting and are not paused, so the gate is asked again now. For when
    /// what the gate would answer has changed, such as the hours it allows
    /// work in: a shift the gate put off waits for the time the gate gave
    /// then, which may no longer be right. Every lane of theirs with wakes
    /// waiting is due. Returns how many agents are due.
    pub async fn recheck(&self, agents: &[String]) -> Result<u64, Error> {
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        let due = tx
            .query(
                "WITH due AS (
                     UPDATE agent_shift.lanes l SET due_at = clock_timestamp()
                     FROM agent_shift.agents a
                     WHERE a.id = l.agent AND l.agent = ANY($1) AND l.pending_since IS NOT NULL AND NOT a.paused
                     RETURNING l.agent)
                 SELECT DISTINCT agent FROM due",
                &[&agents],
            )
            .await?;
        for row in &due {
            let id: String = row.get(0);
            notify(&*tx, &id).await?;
        }
        tx.commit().await?;
        Ok(due.len() as u64)
    }

    /// Cancels a running shift (T12). The record says `cancelled` at once,
    /// with the reason, and its wakes count as answered. The worker running
    /// it hears of it within moments, drops the executor's run and calls
    /// [`Executor::stop`] with the key. Returns whether the shift was
    /// running: one that has ended cannot be cancelled.
    pub async fn cancel(&self, key: &str, reason: &str) -> Result<bool, Error> {
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        let row = tx
            .query_opt(
                "UPDATE agent_shift.shifts
                 SET status = 'cancelled', outcome = jsonb_build_object('cancelled', $2::text),
                     ended_at = clock_timestamp(), lease_until = NULL
                 WHERE id = $1 AND status = 'running'
                 RETURNING agent",
                &[&key, &reason],
            )
            .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let agent: String = row.get(0);
        // The first tells the worker running it; the second tells every
        // worker that a slot is free and the agent may have more wakes.
        tx.execute("SELECT pg_notify($1, $2)", &[&CANCEL_CHANNEL, &key])
            .await?;
        notify(&*tx, &agent).await?;
        tx.commit().await?;
        Ok(true)
    }

    /// One shift's record, with the wakes it answered.
    pub async fn shift(&self, key: &str) -> Result<Option<ShiftRecord>, Error> {
        let conn = self.inner.pool.get().await?;
        let rows = conn
            .query(&format!("{SHIFT_COLUMNS} WHERE id = $1"), &[&key])
            .await?;
        let mut shifts = self.with_wakes(&rows).await?;
        Ok(shifts.pop())
    }

    /// An agent's latest shifts, newest first, each with the wakes it answered.
    pub async fn shifts(&self, agent: &str, limit: i64) -> Result<Vec<ShiftRecord>, Error> {
        let conn = self.inner.pool.get().await?;
        let rows = conn
            .query(
                &format!("{SHIFT_COLUMNS} WHERE agent = $1 ORDER BY created_at DESC, id LIMIT $2"),
                &[&agent, &limit],
            )
            .await?;
        self.with_wakes(&rows).await
    }

    /// An agent's latest wakes, newest first, answered or not, each with
    /// the shift that answered it.
    pub async fn wakes(&self, agent: &str, limit: i64) -> Result<Vec<WakeRecord>, Error> {
        let conn = self.inner.pool.get().await?;
        let rows = conn
            .query(
                "SELECT id, source, reason, dedup_key, created_at, shift_id, lane FROM agent_shift.wakes
                 WHERE agent = $1 ORDER BY id DESC LIMIT $2",
                &[&agent, &limit],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|w| WakeRecord {
                id: w.get(0),
                source: w.get(1),
                reason: w.get(2),
                key: w.get(3),
                created_at: w.get(4),
                shift: w.get(5),
                lane: w.get(6),
            })
            .collect())
    }

    /// An agent's lanes, the soonest due first, then those with nothing to do.
    pub async fn lanes(&self, agent: &str) -> Result<Vec<LaneRecord>, Error> {
        let conn = self.inner.pool.get().await?;
        let rows = conn
            .query(
                "SELECT l.lane, l.due_at, l.priority, l.limits, l.waiting_for,
                     (SELECT s.id FROM agent_shift.shifts s
                      WHERE s.agent = l.agent AND s.lane = l.lane AND s.status = 'running')
                 FROM agent_shift.lanes l WHERE l.agent = $1
                 ORDER BY l.due_at NULLS LAST, l.lane",
                &[&agent],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| LaneRecord {
                lane: r.get(0),
                due_at: r.get(1),
                priority: r.get(2),
                limits: r.get(3),
                waiting_for: r.get(4),
                running: r.get(5),
            })
            .collect())
    }

    /// An agent's state: paused or not, wakes waiting, a shift running.
    /// `None` if agent-shift has never heard of it.
    pub async fn agent(&self, agent: &str) -> Result<Option<AgentRecord>, Error> {
        let conn = self.inner.pool.get().await?;
        let row = conn
            .query_opt(
                "SELECT a.id, a.paused, a.paused_reason,
                     (SELECT min(l.due_at) FROM agent_shift.lanes l WHERE l.agent = a.id),
                     (SELECT count(*) FROM agent_shift.wakes w WHERE w.agent = a.id AND w.shift_id IS NULL),
                     coalesce((SELECT array_agg(s.id ORDER BY s.started_at, s.id) FROM agent_shift.shifts s
                               WHERE s.agent = a.id AND s.status = 'running'), '{}')
                 FROM agent_shift.agents a WHERE a.id = $1",
                &[&agent],
            )
            .await?;
        Ok(row.map(|r| AgentRecord {
            id: r.get(0),
            paused: r.get(1),
            paused_reason: r.get(2),
            due_at: r.get(3),
            unanswered: r.get(4),
            running: r.get(5),
        }))
    }

    async fn with_wakes(&self, rows: &[Row]) -> Result<Vec<ShiftRecord>, Error> {
        let mut shifts = rows
            .iter()
            .map(shift_record)
            .collect::<Result<Vec<_>, _>>()?;
        let keys: Vec<&str> = shifts.iter().map(|s| s.key.as_str()).collect();
        let conn = self.inner.pool.get().await?;
        let wakes = conn
            .query(
                "SELECT shift_id, id, source, reason, dedup_key, created_at, lane FROM agent_shift.wakes
                 WHERE shift_id = ANY($1) ORDER BY id",
                &[&keys],
            )
            .await?;
        for w in &wakes {
            let shift_id: String = w.get(0);
            if let Some(shift) = shifts.iter_mut().find(|s| s.key == shift_id) {
                shift.wakes.push(WakeRecord {
                    id: w.get(1),
                    source: w.get(2),
                    reason: w.get(3),
                    key: w.get(4),
                    created_at: w.get(5),
                    shift: Some(shift_id),
                    lane: w.get(6),
                });
            }
        }
        Ok(shifts)
    }
}

const SHIFT_COLUMNS: &str =
    "SELECT id, agent, status, attempt, gate_decision, gate_reason, outcome, wait_key,
     started_at, ended_at, lane, limits FROM agent_shift.shifts";

fn shift_record(r: &Row) -> Result<ShiftRecord, Error> {
    let status: String = r.get(2);
    let status = match status.as_str() {
        "running" => Status::Running,
        "done" => Status::Done,
        "failed" => Status::Failed,
        "refused" => Status::Refused,
        "deferred" => Status::Deferred,
        "waiting" => Status::Waiting,
        "cancelled" => Status::Cancelled,
        other => return Err(Error::Schema(format!("unknown shift status {other:?}"))),
    };
    let gate: Option<String> = r.get(4);
    let gate = match gate.as_deref() {
        None => None,
        Some("allow") => Some(GateAnswer::Allow),
        Some("refuse") => Some(GateAnswer::Refuse),
        Some("retry") => Some(GateAnswer::Retry),
        Some("error") => Some(GateAnswer::Error),
        Some(other) => return Err(Error::Schema(format!("unknown gate decision {other:?}"))),
    };
    Ok(ShiftRecord {
        key: r.get(0),
        agent: r.get(1),
        status,
        attempt: r.get(3),
        gate,
        gate_reason: r.get(5),
        outcome: r.get(6),
        wait_key: r.get(7),
        started_at: r.get(8),
        ended_at: r.get(9),
        lane: r.get(10),
        limits: r.get(11),
        wakes: Vec::new(),
    })
}
