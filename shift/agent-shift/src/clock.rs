//! The clock: timers, schedules and wait timeouts (T2 and T11 of RFC 0002).
//!
//! Setting a timer or schedule writes a row. A worker's run loop promotes
//! rows that have come due into wakes, under the claim lock, in one
//! transaction per pass: the timer is deleted, the schedule moves on, the
//! wait times out, and the wakes are written, or none of it is. Each wake
//! carries a key naming the timer, tick or wait, so even a repeat could not
//! wake the agent twice.

use std::time::{Duration, SystemTime};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};
use serde_json::{Value, json};
use tokio_postgres::Transaction;

use crate::cron::Cron;
use crate::hooks::kill_point;
use crate::schedule::{Backfill, Every, Limit, Planned, Schedule, Timer};
use crate::wake::{Wake, wake};
use crate::{Error, Executor, Gate, Runtime};

/// The most rows of each kind promoted in one pass. A schedule with more
/// missed ticks than this carries on in the next pass.
const BATCH: i64 = 100;

/// Who set a timer or schedule. An agent's own are held to the limits, and
/// wake it with source `self`.
#[derive(Clone, Copy, PartialEq)]
enum Owner {
    App,
    Agent,
}

impl Owner {
    fn as_str(self) -> &'static str {
        match self {
            Owner::App => "app",
            Owner::Agent => "agent",
        }
    }
}

impl<G: Gate, E: Executor> Runtime<G, E> {
    /// Sets a one-off timer for an agent, with source `timer`. Setting the
    /// same agent and key again moves it.
    pub async fn set_timer(&self, timer: &Timer) -> Result<(), Error> {
        self.put_timer(timer, Owner::App).await
    }

    /// Removes a timer. Returns whether there was one.
    pub async fn cancel_timer(&self, agent: &str, key: &str) -> Result<bool, Error> {
        self.remove("timers", agent, key, None).await
    }

    /// Adds a schedule for an agent, or replaces the one with the same key.
    /// Its ticks wake the agent with source `schedule`.
    pub async fn add_schedule(&self, schedule: &Schedule) -> Result<(), Error> {
        self.put_schedule(schedule, Owner::App).await
    }

    /// Removes a schedule. Returns whether there was one.
    pub async fn remove_schedule(&self, agent: &str, key: &str) -> Result<bool, Error> {
        self.remove("schedules", agent, key, None).await
    }

    /// When a schedule next wakes its agent, whoever set it: for an
    /// application's pages, which show what is coming. `None` when there is
    /// no schedule under the key, or it has ended.
    pub async fn next_tick(&self, agent: &str, key: &str) -> Result<Option<SystemTime>, Error> {
        let conn = self.inner.pool.get().await?;
        let row = conn
            .query_opt(
                "SELECT next_at FROM agent_shift.schedules WHERE agent = $1 AND key = $2",
                &[&agent, &key],
            )
            .await?;
        Ok(row.map(|r| r.get(0)))
    }

    /// A timer an agent sets for itself, through a tool the application gives
    /// it, after the application's own checks. It wakes the agent with source
    /// `self` and the timer's reason, the agent's note to itself. Setting the
    /// same key again moves it. Refused with [`Error::Limit`] over the
    /// limits in [`crate::Config::self_limits`].
    pub async fn wake_at(&self, timer: &Timer) -> Result<(), Error> {
        self.put_timer(timer, Owner::Agent).await
    }

    /// A schedule an agent sets for itself. Like [`Runtime::wake_at`], its
    /// ticks have source `self`, and it is held to the limits: it needs a
    /// count or an end, and ticks no more often than the shortest interval.
    pub async fn schedule_for(&self, schedule: &Schedule) -> Result<(), Error> {
        self.put_schedule(schedule, Owner::Agent).await
    }

    /// The timers and schedules an agent set for itself, soonest first. Not
    /// the application's.
    pub async fn self_schedules(&self, agent: &str) -> Result<Vec<Planned>, Error> {
        let conn = self.inner.pool.get().await?;
        let rows = conn
            .query(
                "SELECT key, fire_at, NULL::text, 'UTC', NULL::bigint, NULL::integer, NULL::timestamptz, reason
                   FROM agent_shift.timers WHERE agent = $1 AND owner = 'agent'
                 UNION ALL
                 SELECT key, next_at, cron, time_zone, interval_ms, remaining, ends_at, reason
                   FROM agent_shift.schedules WHERE agent = $1 AND owner = 'agent'
                 ORDER BY 2, 1",
                &[&agent],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| {
                let cron: Option<String> = r.get(2);
                let interval_ms: Option<i64> = r.get(4);
                let every = match (cron, interval_ms) {
                    (Some(expr), _) => Some(Every::Cron {
                        expr,
                        time_zone: r.get(3),
                    }),
                    (None, Some(ms)) => Some(Every::Interval(Duration::from_millis(ms as u64))),
                    (None, None) => None,
                };
                let remaining: Option<i32> = r.get(5);
                Planned {
                    key: r.get(0),
                    next_at: r.get(1),
                    every,
                    remaining: remaining.map(|n| n as u32),
                    until: r.get(6),
                    reason: r.get(7),
                }
            })
            .collect())
    }

    /// An agent cancels one of its own timers or schedules, for example when
    /// what it was checking on has finished. Returns whether there was one.
    /// The application's are not touched.
    pub async fn cancel_self(&self, agent: &str, key: &str) -> Result<bool, Error> {
        let timer = self
            .remove("timers", agent, key, Some(Owner::Agent))
            .await?;
        let schedule = self
            .remove("schedules", agent, key, Some(Owner::Agent))
            .await?;
        Ok(timer || schedule)
    }

    async fn remove(
        &self,
        table: &str,
        agent: &str,
        key: &str,
        owner: Option<Owner>,
    ) -> Result<bool, Error> {
        let conn = self.inner.pool.get().await?;
        let owner = owner.map(Owner::as_str);
        let sql = format!(
            "DELETE FROM agent_shift.{table} WHERE agent = $1 AND key = $2 AND ($3::text IS NULL OR owner = $3)"
        );
        Ok(conn.execute(&sql, &[&agent, &key, &owner]).await? > 0)
    }

    async fn put_timer(&self, timer: &Timer, owner: Owner) -> Result<(), Error> {
        named(&timer.agent, &timer.key)?;
        let limits = self.inner.config.self_limits;
        if owner == Owner::Agent && timer.at > SystemTime::now() + limits.max_ahead {
            return Err(Error::Limit(Limit::TooFarAhead));
        }
        let source = match owner {
            Owner::App => "timer",
            Owner::Agent => "self",
        };
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        self.admit(&tx, &timer.agent, &timer.key, owner).await?;
        tx.execute(
            "INSERT INTO agent_shift.timers (agent, key, fire_at, source, reason, owner, lane)
             VALUES ($1, $2, $3, $4, $5, $6, $7)
             ON CONFLICT (agent, key) DO UPDATE SET fire_at = excluded.fire_at, source = excluded.source,
                 reason = excluded.reason, owner = excluded.owner, lane = excluded.lane, created_at = now()",
            &[&timer.agent, &timer.key, &timer.at, &source, &timer.reason, &owner.as_str(), &timer.lane],
        )
        .await?;
        notify(&tx, &timer.agent).await?;
        tx.commit().await?;
        Ok(())
    }

    async fn put_schedule(&self, schedule: &Schedule, owner: Owner) -> Result<(), Error> {
        named(&schedule.agent, &schedule.key)?;
        if schedule.count == Some(0) {
            return Err(Error::Invalid(
                "a schedule's count must be at least 1".into(),
            ));
        }
        let now = Timestamp::now();
        let first = following(&schedule.every, now, now)
            .map_err(Error::Invalid)?
            .ok_or_else(|| Error::Invalid("the schedule never ticks".into()))?;
        let mut until = schedule.until.map(timestamp).transpose()?;
        if owner == Owner::Agent {
            let limits = self.inner.config.self_limits;
            if schedule.count.is_none() && until.is_none() {
                return Err(Error::Limit(Limit::NoEnd));
            }
            let latest = now
                .checked_add(signed(limits.max_until)?)
                .map_err(|e| Error::Invalid(e.to_string()))?;
            if until.is_some_and(|u| u > latest) {
                return Err(Error::Limit(Limit::TooFarAhead));
            }
            // A schedule with only a count still ends, at the latest allowed.
            until.get_or_insert(latest);
            if shortest_gap(&schedule.every, first)? < limits.min_interval {
                return Err(Error::Limit(Limit::IntervalTooShort));
            }
        }
        let (cron, time_zone, interval_ms) = match &schedule.every {
            Every::Cron { expr, time_zone } => (Some(expr.as_str()), time_zone.as_str(), None),
            Every::Interval(d) => (None, "UTC", Some(d.as_millis() as i64)),
        };
        let first = SystemTime::from(first);
        let until = until.map(SystemTime::from);
        let count = schedule.count.map(|n| n as i32);
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        self.admit(&tx, &schedule.agent, &schedule.key, owner)
            .await?;
        tx.execute(
            "INSERT INTO agent_shift.schedules
                 (agent, key, cron, time_zone, interval_ms, backfill, next_at, ends_at, remaining, reason, owner, lane)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12)
             ON CONFLICT (agent, key) DO UPDATE SET cron = excluded.cron, time_zone = excluded.time_zone,
                 interval_ms = excluded.interval_ms, backfill = excluded.backfill, next_at = excluded.next_at,
                 ends_at = excluded.ends_at, remaining = excluded.remaining, reason = excluded.reason,
                 owner = excluded.owner, lane = excluded.lane, created_at = now()",
            &[
                &schedule.agent,
                &schedule.key,
                &cron,
                &time_zone,
                &interval_ms,
                &schedule.backfill.as_str(),
                &first,
                &until,
                &count,
                &schedule.reason,
                &owner.as_str(),
                &schedule.lane,
            ],
        )
        .await?;
        notify(&tx, &schedule.agent).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Creates the agent if new. For an agent's own timer or schedule, also
    /// checks the key and the count, with the agent's row locked so that two
    /// requests at once cannot both pass the count.
    async fn admit(
        &self,
        tx: &Transaction<'_>,
        agent: &str,
        key: &str,
        owner: Owner,
    ) -> Result<(), Error> {
        tx.execute(
            "INSERT INTO agent_shift.agents (id) VALUES ($1) ON CONFLICT (id) DO NOTHING",
            &[&agent],
        )
        .await?;
        if owner == Owner::App {
            return Ok(());
        }
        tx.execute(
            "SELECT 1 FROM agent_shift.agents WHERE id = $1 FOR UPDATE",
            &[&agent],
        )
        .await?;
        let row = tx
            .query_one(
                "SELECT
                     EXISTS (SELECT 1 FROM agent_shift.timers WHERE agent = $1 AND key = $2 AND owner = 'app')
                  OR EXISTS (SELECT 1 FROM agent_shift.schedules WHERE agent = $1 AND key = $2 AND owner = 'app'),
                     (SELECT count(*) FROM agent_shift.timers WHERE agent = $1 AND key <> $2 AND owner = 'agent')
                   + (SELECT count(*) FROM agent_shift.schedules WHERE agent = $1 AND key <> $2 AND owner = 'agent')",
                &[&agent, &key],
            )
            .await?;
        let app_key: bool = row.get(0);
        let others: i64 = row.get(1);
        if app_key {
            return Err(Error::Limit(Limit::KeyInUse));
        }
        if others >= self.inner.config.self_limits.max_active as i64 {
            return Err(Error::Limit(Limit::TooMany));
        }
        Ok(())
    }

    /// T2: turns timers, schedule ticks and wait timeouts that have come due
    /// into wakes, in one transaction under the claim lock.
    pub(crate) async fn promote(&self) -> Result<(), Error> {
        let merge = self.merge();
        let grace = signed(self.inner.config.schedule_grace)?;
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        tx.execute(
            "SELECT pg_advisory_xact_lock(hashtext('agent-shift claim'))",
            &[],
        )
        .await?;
        let now_at: SystemTime = tx.query_one("SELECT clock_timestamp()", &[]).await?.get(0);
        let now = timestamp(now_at)?;

        let timers = tx
            .query(
                "DELETE FROM agent_shift.timers t USING (
                     SELECT agent, key FROM agent_shift.timers WHERE fire_at <= $1 ORDER BY fire_at LIMIT $2
                 ) due
                 WHERE t.agent = due.agent AND t.key = due.key
                 RETURNING t.agent, t.key, t.fire_at, t.source, t.reason, t.lane",
                &[&now_at, &BATCH],
            )
            .await?;
        for t in &timers {
            let (agent, key, at): (String, String, SystemTime) = (t.get(0), t.get(1), t.get(2));
            let source: String = t.get(3);
            let lane: String = t.get(5);
            let w = Wake::new(&agent, &source)
                .reason(t.get(4))
                .key(&format!("timer:{key}@{}", timestamp(at)?))
                .lane(&lane);
            wake(&*tx, &merge, &w).await?;
        }

        let timeouts = tx
            .query(
                "UPDATE agent_shift.waits SET status = 'timed_out', ended_at = $1
                 WHERE id IN (SELECT id FROM agent_shift.waits
                              WHERE status = 'open' AND timeout_at <= $1 ORDER BY timeout_at LIMIT $2)
                 RETURNING id, key, agent, lane",
                &[&now_at, &BATCH],
            )
            .await?;
        for w in &timeouts {
            let (id, key, agent, lane): (i64, String, String, String) =
                (w.get(0), w.get(1), w.get(2), w.get(3));
            let w = Wake::new(&agent, "timeout")
                .reason(json!({ "wait": key }))
                .key(&format!("wait:{id}"))
                .lane(&lane);
            wake(&*tx, &merge, &w).await?;
        }

        let schedules = tx
            .query(
                "SELECT agent, key, cron, time_zone, interval_ms, backfill, next_at, ends_at, remaining, reason, owner, lane
                 FROM agent_shift.schedules WHERE next_at <= $1 ORDER BY next_at LIMIT $2",
                &[&now_at, &BATCH],
            )
            .await?;
        for s in &schedules {
            let (agent, key): (String, String) = (s.get(0), s.get(1));
            let backfill: String = s.get(5);
            let reason: Value = s.get(9);
            let owner: String = s.get(10);
            let lane: String = s.get(11);
            let source = if owner == "agent" { "self" } else { "schedule" };
            let due = match every_from_row(s.get(2), s.get(3), s.get(4)).and_then(|every| {
                let stored = Stored {
                    every,
                    backfill: if backfill == "all" {
                        Backfill::All
                    } else {
                        Backfill::Skip
                    },
                    next_at: timestamp(s.get::<_, SystemTime>(6))?,
                    until: s
                        .get::<_, Option<SystemTime>>(7)
                        .map(timestamp)
                        .transpose()?,
                    remaining: s.get::<_, Option<i32>>(8).map(|n| n as u32),
                };
                due(&stored, now, grace, BATCH as usize).map_err(Error::Invalid)
            }) {
                Ok(due) => due,
                Err(e) => {
                    // Checked when it was set, so only a changed time zone
                    // database or a row the table's checks forbid could
                    // bring this here. Drop the schedule rather than stop
                    // every other.
                    eprintln!("agent-shift: schedule {agent}/{key}: {e}; removing it");
                    Due {
                        fire: vec![],
                        next: None,
                    }
                }
            };
            for tick in &due.fire {
                let w = Wake::new(&agent, source)
                    .reason(reason.clone())
                    .key(&format!("schedule:{key}@{tick}"))
                    .lane(&lane);
                wake(&*tx, &merge, &w).await?;
            }
            match due.next {
                Some((next, remaining)) => {
                    let next = SystemTime::from(next);
                    let remaining = remaining.map(|n| n as i32);
                    tx.execute(
                        "UPDATE agent_shift.schedules SET next_at = $3, remaining = $4 WHERE agent = $1 AND key = $2",
                        &[&agent, &key, &next, &remaining],
                    )
                    .await?;
                }
                None => {
                    tx.execute(
                        "DELETE FROM agent_shift.schedules WHERE agent = $1 AND key = $2",
                        &[&agent, &key],
                    )
                    .await?;
                }
            }
        }
        tx.commit().await?;
        if !(timers.is_empty() && timeouts.is_empty() && schedules.is_empty()) {
            kill_point("after-promote");
        }
        Ok(())
    }
}

/// Tells waiting workers that something changed for the agent, when the
/// transaction commits, so they look again at when to wake.
async fn notify(tx: &Transaction<'_>, agent: &str) -> Result<(), Error> {
    tx.execute("SELECT pg_notify('agent_shift', $1)", &[&agent])
        .await?;
    Ok(())
}

fn named(agent: &str, key: &str) -> Result<(), Error> {
    if agent.is_empty() || key.is_empty() {
        return Err(Error::Invalid(
            "a timer or schedule needs an agent and a key".into(),
        ));
    }
    Ok(())
}

/// Reads the way a schedule repeats from its stored columns: the table
/// holds exactly one of `cron` and `interval_ms`, so neither is an error.
fn every_from_row(
    cron: Option<String>,
    time_zone: String,
    interval_ms: Option<i64>,
) -> Result<Every, Error> {
    match (cron, interval_ms) {
        (Some(expr), _) => Ok(Every::Cron { expr, time_zone }),
        (None, Some(ms)) => Ok(Every::Interval(Duration::from_millis(ms as u64))),
        (None, None) => Err(Error::Schema(
            "a schedule has neither cron nor interval_ms".into(),
        )),
    }
}

/// A time as a `jiff` timestamp, or an error if it is out of range.
pub(crate) fn timestamp(t: SystemTime) -> Result<Timestamp, Error> {
    Timestamp::try_from(t).map_err(|e| Error::Invalid(format!("time out of range: {e}")))
}

fn signed(d: Duration) -> Result<SignedDuration, Error> {
    SignedDuration::try_from(d).map_err(|e| Error::Invalid(format!("duration out of range: {e}")))
}

/// A schedule as stored, for working out its ticks.
pub(crate) struct Stored {
    pub every: Every,
    pub backfill: Backfill,
    pub next_at: Timestamp,
    pub until: Option<Timestamp>,
    pub remaining: Option<u32>,
}

/// The ticks to fire now, and where the schedule goes next: `None` if it
/// has ended.
#[derive(Debug, PartialEq)]
pub(crate) struct Due {
    pub fire: Vec<Timestamp>,
    pub next: Option<(Timestamp, Option<u32>)>,
}

/// Works out a due schedule's ticks at `now`, at most `max` of them.
pub(crate) fn due(
    s: &Stored,
    now: Timestamp,
    grace: SignedDuration,
    max: usize,
) -> Result<Due, String> {
    let anchor = s.next_at;
    let mut next = Some(s.next_at);
    if s.backfill == Backfill::Skip {
        // Ticks older than the grace are dropped: start from the first tick
        // at or after the cut-off.
        let cutoff = now.checked_sub(grace).map_err(|e| e.to_string())?;
        if s.next_at < cutoff {
            let just_before = cutoff
                .checked_sub(SignedDuration::from_nanos(1))
                .map_err(|e| e.to_string())?;
            next = following(&s.every, just_before, anchor)?;
        }
    }
    let mut fire = Vec::new();
    let mut remaining = s.remaining;
    while let Some(tick) = next {
        if tick > now || fire.len() >= max {
            break;
        }
        if s.until.is_some_and(|u| tick > u) {
            next = None;
            break;
        }
        fire.push(tick);
        remaining = remaining.map(|n| n - 1);
        if remaining == Some(0) {
            next = None;
            break;
        }
        next = following(&s.every, tick, anchor)?;
    }
    if let (Some(tick), Some(until)) = (next, s.until)
        && tick > until
    {
        next = None;
    }
    Ok(Due {
        fire,
        next: next.map(|t| (t, remaining)),
    })
}

/// The first tick strictly after `after`. An interval schedule ticks at
/// `anchor` plus whole intervals.
pub(crate) fn following(
    every: &Every,
    after: Timestamp,
    anchor: Timestamp,
) -> Result<Option<Timestamp>, String> {
    match every {
        Every::Cron { expr, time_zone } => {
            let tz =
                TimeZone::get(time_zone).map_err(|e| format!("time zone {time_zone:?}: {e}"))?;
            Ok(Cron::parse(expr)?.next(after, &tz))
        }
        Every::Interval(interval) => {
            let step = interval.as_nanos() as i128;
            if step == 0 {
                return Err("an interval must be above zero".into());
            }
            if after < anchor {
                return Ok(Some(anchor));
            }
            let since = after.as_nanosecond() - anchor.as_nanosecond();
            let at = anchor.as_nanosecond() + (since / step + 1) * step;
            Ok(Timestamp::from_nanosecond(at).ok())
        }
    }
}

/// The shortest time between two ticks, over the next few, for the limit
/// on an agent's own schedules.
fn shortest_gap(every: &Every, first: Timestamp) -> Result<Duration, Error> {
    if let Every::Interval(d) = every {
        return Ok(*d);
    }
    let mut shortest = Duration::MAX;
    let mut tick = first;
    for _ in 0..20 {
        let Some(next) = following(every, tick, first).map_err(Error::Invalid)? else {
            break;
        };
        let gap = Duration::try_from(next.duration_since(tick)).unwrap_or(Duration::ZERO);
        shortest = shortest.min(gap);
        tick = next;
    }
    Ok(shortest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> Timestamp {
        s.parse().unwrap()
    }

    fn every_minute(backfill: Backfill, next: &str) -> Stored {
        Stored {
            every: Every::Interval(Duration::from_secs(60)),
            backfill,
            next_at: at(next),
            until: None,
            remaining: None,
        }
    }

    #[test]
    fn a_stored_schedule_with_neither_cron_nor_interval_is_an_error() {
        let every = every_from_row(None, "UTC".into(), None);
        assert!(matches!(every, Err(Error::Schema(_))));
        let every = every_from_row(None, "UTC".into(), Some(1500)).unwrap();
        assert!(matches!(every, Every::Interval(d) if d == Duration::from_millis(1500)));
    }

    const GRACE: SignedDuration = SignedDuration::from_secs(30);

    #[test]
    fn backfill_all_fires_every_missed_tick() {
        let due = due(
            &every_minute(Backfill::All, "2026-03-01T10:00:00Z"),
            at("2026-03-01T10:03:10Z"),
            GRACE,
            100,
        )
        .unwrap();
        assert_eq!(
            due.fire,
            vec![
                at("2026-03-01T10:00:00Z"),
                at("2026-03-01T10:01:00Z"),
                at("2026-03-01T10:02:00Z"),
                at("2026-03-01T10:03:00Z")
            ]
        );
        assert_eq!(due.next, Some((at("2026-03-01T10:04:00Z"), None)));
    }

    #[test]
    fn backfill_skip_fires_only_a_tick_within_the_grace() {
        let due_now = due(
            &every_minute(Backfill::Skip, "2026-03-01T10:00:00Z"),
            at("2026-03-01T10:03:10Z"),
            GRACE,
            100,
        )
        .unwrap();
        assert_eq!(due_now.fire, vec![at("2026-03-01T10:03:00Z")]);
        let late = due(
            &every_minute(Backfill::Skip, "2026-03-01T10:00:00Z"),
            at("2026-03-01T10:03:40Z"),
            GRACE,
            100,
        )
        .unwrap();
        assert_eq!(late.fire, vec![], "10:03 is 40s old, past the grace");
        assert_eq!(late.next, Some((at("2026-03-01T10:04:00Z"), None)));
    }

    #[test]
    fn a_count_ends_the_schedule() {
        let mut s = every_minute(Backfill::All, "2026-03-01T10:00:00Z");
        s.remaining = Some(2);
        let due = due(&s, at("2026-03-01T10:05:00Z"), GRACE, 100).unwrap();
        assert_eq!(due.fire.len(), 2);
        assert_eq!(due.next, None);
        s.remaining = Some(3);
        let first = super::due(&s, at("2026-03-01T10:00:10Z"), GRACE, 100).unwrap();
        assert_eq!(first.next, Some((at("2026-03-01T10:01:00Z"), Some(2))));
    }

    #[test]
    fn an_end_time_ends_the_schedule() {
        let mut s = every_minute(Backfill::All, "2026-03-01T10:00:00Z");
        s.until = Some(at("2026-03-01T10:01:30Z"));
        let due = due(&s, at("2026-03-01T10:05:00Z"), GRACE, 100).unwrap();
        assert_eq!(
            due.fire,
            vec![at("2026-03-01T10:00:00Z"), at("2026-03-01T10:01:00Z")]
        );
        assert_eq!(due.next, None);
    }

    #[test]
    fn a_long_backlog_is_fired_in_batches() {
        let due = due(
            &every_minute(Backfill::All, "2026-03-01T00:00:00Z"),
            at("2026-03-02T00:00:00Z"),
            GRACE,
            100,
        )
        .unwrap();
        assert_eq!(due.fire.len(), 100);
        assert_eq!(due.next, Some((at("2026-03-01T01:40:00Z"), None)));
    }

    #[test]
    fn intervals_keep_to_their_anchor() {
        let every = Every::Interval(Duration::from_secs(60));
        let anchor = at("2026-03-01T10:00:00Z");
        assert_eq!(
            following(&every, at("2026-03-01T10:02:30Z"), anchor).unwrap(),
            Some(at("2026-03-01T10:03:00Z"))
        );
        assert_eq!(
            following(&every, at("2026-03-01T10:03:00Z"), anchor).unwrap(),
            Some(at("2026-03-01T10:04:00Z"))
        );
        assert_eq!(
            following(&every, at("2026-03-01T09:00:00Z"), anchor).unwrap(),
            Some(anchor)
        );
    }

    #[test]
    fn the_shortest_gap_of_a_cron_schedule() {
        let every = Every::Cron {
            expr: "0,5 * * * *".into(),
            time_zone: "UTC".into(),
        };
        let first = following(
            &every,
            at("2026-03-01T10:01:00Z"),
            at("2026-03-01T10:01:00Z"),
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            shortest_gap(&every, first).unwrap(),
            Duration::from_secs(300)
        );
    }
}
