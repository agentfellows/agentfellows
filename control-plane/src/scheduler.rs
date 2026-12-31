//! The scheduler seam (RFC 0037): what the server asks of whatever decides
//! when agents' work starts, and its one implementation, agent-shift.
//!
//! The server hands a scheduler *asks*: requests for an agent's work, each
//! on a lane, under limits, at a priority. The scheduler merges asks that
//! come together, starts one piece of work per lane at a time while every
//! limit has room, and calls back into the server through a [`Worker`]:
//! first to decide whether the work may start now (the agent's pre-flight),
//! then to run it, and to stop it if the scheduler drops it.
//!
//! An ask is written in the transaction of the change it answers, so a
//! change and the work it asks for are kept or lost together. That is the
//! [`Intake`]: agent-shift writes into its own tables in the server's
//! database; a scheduler elsewhere would take asks from an outbox written
//! here. Everything else goes through the [`Scheduler`] the server starts.
//!
//! The contract every implementation keeps is written down as tests in
//! `tests/scheduler.rs`, run against agent-shift in CI: asks merge, a lane
//! runs one piece of work at a time and lanes run side by side, every
//! limit holds, the most urgent goes first, the gate is heard, and work cut
//! off by a crash runs again.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use deadpool_postgres::Pool;
use serde_json::Value;
use tokio_postgres::Transaction;

use crate::Error;

/// A future a trait object can return.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// How asks that come together merge into one piece of work: those within
/// `window` of each other, for at most `limit` after the first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Merge {
    pub window: Duration,
    pub limit: Duration,
}

/// A request for an agent's work.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub agent: String,
    /// What kind of thing asked, such as `api` or `escalation`.
    pub source: String,
    /// What the work is to do, the server's own; given back with the work.
    pub reason: Value,
    /// A second ask with the same key asks for nothing more, then
    /// or later: a key names one event.
    pub key: Option<String>,
    /// The piece of the agent's work it belongs to: one at a time per lane.
    /// Empty for the agent's own lane.
    pub lane: String,
    /// The limits its work takes a place in, beside its agent's own.
    pub limits: Vec<String>,
    /// Higher starts first when places are short; none keeps the lane's.
    pub priority: Option<i16>,
    pub merge: Merge,
}

/// One ask, as its work receives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Received {
    pub source: String,
    pub reason: Value,
    pub key: Option<String>,
}

/// A piece of work the scheduler starts: the asks it answers. `attempt` is
/// above 1 when work cut off by a crash runs again under the same key.
#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    pub key: String,
    pub agent: String,
    pub lane: String,
    pub attempt: i32,
    pub asks: Vec<Received>,
}

/// The server's answer before work starts.
#[derive(Clone, Debug, PartialEq)]
pub enum Verdict {
    Allow,
    /// Not at all: its asks count as answered.
    Refuse {
        reason: String,
    },
    /// Not before `at`: its asks wait, holding no place.
    RetryAt {
        at: SystemTime,
        reason: String,
    },
}

/// How work ended.
#[derive(Clone, Debug, PartialEq)]
pub enum Ended {
    Done(Value),
    Failed(String),
    /// The agent waits for the signal `key`. A signal with the key asks
    /// for the agent's work with source `signal` and the reason
    /// `{"wait": key, "payload": payload}`; none within `timeout`, and it
    /// is asked for with source `timeout` and `{"wait": key}`. A signal
    /// sent before the wait began is kept, and taken at once.
    Wait {
        key: String,
        timeout: Option<Duration>,
    },
}

/// What the server does with the work a scheduler starts. `run` may be
/// called again for the same key after a crash, so it must be harmless to
/// repeat.
pub trait Worker: Send + Sync + 'static {
    fn decide<'a>(&'a self, work: &'a Work) -> BoxFuture<'a, Result<Verdict, String>>;
    fn run(&self, work: Work) -> BoxFuture<'_, Result<Ended, String>>;
    /// Stops whatever the work started, when the scheduler drops it.
    fn stop<'a>(&'a self, work: &'a Work) -> BoxFuture<'a, ()>;
}

/// A limit, with how much of it is taken.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyedLimit {
    pub key: String,
    pub places: i32,
    pub running: i64,
}

/// One lane of an agent's work: whether work runs on it, and when it waits
/// for a place, the limit that is full, such as `agent:<id> 3 of 3`.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneState {
    pub lane: String,
    pub running: bool,
    pub waiting_for: Option<String>,
}

/// An ask as recorded, with the work that answered it, if any has.
#[derive(Clone, Debug, PartialEq)]
pub struct AskRecord {
    pub id: i64,
    pub source: String,
    pub reason: Value,
    pub key: Option<String>,
    pub lane: String,
    pub created_at: SystemTime,
    pub work: Option<String>,
}

/// A piece of work as recorded: how it ended, or why the gate refused or
/// put it off, and the asks it answered.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkRecord {
    pub key: String,
    pub agent: String,
    /// `running`, `done`, `failed`, `refused`, `deferred`, `waiting` or
    /// `cancelled`.
    pub status: String,
    pub attempt: i32,
    /// `allow`, `refuse`, `retry` or `error`, once the gate has answered.
    pub gate: Option<String>,
    pub gate_reason: Option<String>,
    pub outcome: Option<Value>,
    pub wait_key: Option<String>,
    pub started_at: SystemTime,
    pub ended_at: Option<SystemTime>,
    pub asks: Vec<AskRecord>,
}

/// Work on a cron, in its time zone; ticks missed while nothing ran are
/// made up.
#[derive(Clone, Debug, PartialEq)]
pub struct Repeat {
    pub agent: String,
    pub key: String,
    pub cron: String,
    pub time_zone: String,
    pub reason: Value,
}

/// Work asked for once, at a time.
#[derive(Clone, Debug, PartialEq)]
pub struct Once {
    pub agent: String,
    pub key: String,
    pub at: SystemTime,
    pub reason: Value,
    /// The lane its work runs on; empty for the agent's own.
    pub lane: String,
}

/// Where asks are written, in the transaction of the change they answer.
pub trait Intake: Send + Sync {
    /// Answers whether the ask was new: one with the same key still
    /// waiting is not.
    fn ask<'a>(
        &'a self,
        tx: &'a Transaction<'_>,
        ask: &'a Ask,
    ) -> BoxFuture<'a, Result<bool, Error>>;
    /// Sends the signal `key`, which ends the wait on it ([`Ended::Wait`]).
    /// Answers whether a wait took it; a signal no wait has taken is kept
    /// for the next wait on its key.
    fn signal<'a>(
        &'a self,
        tx: &'a Transaction<'_>,
        key: &'a str,
        payload: &'a Value,
        merge: Merge,
    ) -> BoxFuture<'a, Result<bool, Error>>;
    /// Removes everything kept of an agent deleted for good: its asks, its
    /// work, its repeats and its limits. Answers false, removing nothing,
    /// while work of it is going. The last thing its transaction does: a
    /// scheduler may start no work of any agent until that ends.
    fn forget<'a>(
        &'a self,
        tx: &'a Transaction<'_>,
        agent: &'a str,
    ) -> BoxFuture<'a, Result<bool, Error>>;
}

/// What the server asks of the scheduler it runs beside.
pub trait Scheduler: Send + Sync {
    /// At most `places` pieces of work at once among those under `key`.
    fn set_limit<'a>(&'a self, key: &'a str, places: i32) -> BoxFuture<'a, Result<(), Error>>;
    /// Answers whether there was one.
    fn remove_limit<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<bool, Error>>;
    fn limits(&self) -> BoxFuture<'_, Result<Vec<KeyedLimit>, Error>>;
    fn lanes<'a>(&'a self, agent: &'a str) -> BoxFuture<'a, Result<Vec<LaneState>, Error>>;
    /// Asks the gate again now for these agents' asks put off until later.
    /// Answers how many agents are due again.
    fn recheck<'a>(&'a self, agents: &'a [String]) -> BoxFuture<'a, Result<u64, Error>>;
    /// An agent's latest work, newest first.
    fn work<'a>(
        &'a self,
        agent: &'a str,
        limit: i64,
    ) -> BoxFuture<'a, Result<Vec<WorkRecord>, Error>>;
    /// An agent's latest asks, newest first, leaving out those from
    /// `leave_out`.
    fn asks<'a>(
        &'a self,
        agent: &'a str,
        leave_out: &'a str,
        limit: i64,
    ) -> BoxFuture<'a, Result<Vec<AskRecord>, Error>>;
    fn add_repeat<'a>(&'a self, r: &'a Repeat) -> BoxFuture<'a, Result<(), Error>>;
    fn remove_repeat<'a>(
        &'a self,
        agent: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>>;
    /// When a repeat next asks for work; `None` when there is none under
    /// the key, or it has ended.
    fn next_repeat<'a>(
        &'a self,
        agent: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<SystemTime>, Error>>;
    /// Asks for work once, at its time; the same agent and key again moves
    /// it.
    fn set_once<'a>(&'a self, o: &'a Once) -> BoxFuture<'a, Result<(), Error>>;
    fn remove_once<'a>(&'a self, agent: &'a str, key: &'a str) -> BoxFuture<'a, Result<(), Error>>;
}

/// The intake asks go to: agent-shift's, unless the server installed
/// another before it started taking requests.
pub fn intake() -> &'static dyn Intake {
    static AGENT_SHIFT: AgentShiftIntake = AgentShiftIntake;
    match INTAKE.get() {
        Some(i) => i.as_ref(),
        None => &AGENT_SHIFT,
    }
}

static INTAKE: OnceLock<Box<dyn Intake>> = OnceLock::new();

/// Installs the intake asks go to, once, before the server takes requests.
/// Answers false if one was installed already.
pub fn install_intake(i: Box<dyn Intake>) -> bool {
    INTAKE.set(i).is_ok()
}

// agent-shift, the scheduler the server runs today: a library on the
// server's own Postgres, so its intake is a write in the same transaction.

/// agent-shift's error as the crate's.
pub(crate) fn shift_error(e: agent_shift::Error) -> Error {
    match e {
        agent_shift::Error::Database(e) => Error::Database(e),
        other => Error::Invalid(other.to_string()),
    }
}

/// Writes asks into agent-shift's tables.
pub struct AgentShiftIntake;

impl Intake for AgentShiftIntake {
    fn ask<'a>(
        &'a self,
        tx: &'a Transaction<'_>,
        ask: &'a Ask,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(async move {
            let limits: Vec<&str> = ask.limits.iter().map(String::as_str).collect();
            let mut w = agent_shift::Wake::new(&ask.agent, &ask.source)
                .reason(ask.reason.clone())
                .lane(&ask.lane)
                .limits(&limits);
            if let Some(p) = ask.priority {
                w = w.priority(p);
            }
            if let Some(k) = &ask.key {
                w = w.key(k);
            }
            let merge = agent_shift::Merge {
                window: ask.merge.window,
                limit: ask.merge.limit,
            };
            agent_shift::wake(tx, &merge, &w).await.map_err(shift_error)
        })
    }

    fn signal<'a>(
        &'a self,
        tx: &'a Transaction<'_>,
        key: &'a str,
        payload: &'a Value,
        merge: Merge,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(async move {
            let merge = agent_shift::Merge {
                window: merge.window,
                limit: merge.limit,
            };
            let delivery = agent_shift::signal(tx, &merge, key, payload)
                .await
                .map_err(shift_error)?;
            Ok(matches!(delivery, agent_shift::Delivery::Delivered { .. }))
        })
    }

    fn forget<'a>(
        &'a self,
        tx: &'a Transaction<'_>,
        agent: &'a str,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(async move {
            agent_shift::forget_agent(tx, agent)
                .await
                .map_err(shift_error)
        })
    }
}

/// How many pieces of work at once: across the server, and for one agent
/// across its lanes (`None`: only the server's number).
#[derive(Clone, Copy, Debug)]
pub struct Places {
    pub max_runs: i64,
    pub per_agent: Option<i64>,
}

/// agent-shift's gate and executor: the server's [`Worker`].
#[derive(Clone)]
struct Bridge {
    worker: Arc<dyn Worker>,
    /// To read a dropped shift's wakes, which `stop` is not given.
    pool: Pool,
}

fn work_of(s: &agent_shift::Shift) -> Work {
    Work {
        key: s.key.clone(),
        agent: s.agent.clone(),
        lane: s.lane.clone(),
        attempt: s.attempt,
        asks: s
            .wakes
            .iter()
            .map(|w| Received {
                source: w.source.clone(),
                reason: w.reason.clone(),
                key: w.key.clone(),
            })
            .collect(),
    }
}

impl agent_shift::Gate for Bridge {
    async fn decide(&self, shift: &agent_shift::Shift) -> Result<agent_shift::Decision, String> {
        Ok(match self.worker.decide(&work_of(shift)).await? {
            Verdict::Allow => agent_shift::Decision::Allow,
            Verdict::Refuse { reason } => agent_shift::Decision::Refuse { reason },
            Verdict::RetryAt { at, reason } => agent_shift::Decision::RetryAt { at, reason },
        })
    }
}

impl agent_shift::Executor for Bridge {
    async fn run(&self, shift: agent_shift::Shift) -> Result<agent_shift::Outcome, String> {
        Ok(match self.worker.run(work_of(&shift)).await? {
            Ended::Done(v) => agent_shift::Outcome::Done(v),
            Ended::Failed(why) => agent_shift::Outcome::Failed(why),
            Ended::Wait { key, timeout } => agent_shift::Outcome::WaitForSignal { key, timeout },
        })
    }

    async fn stop(&self, key: &str) {
        match dropped(&self.pool, key).await {
            Ok(work) => self.worker.stop(&work).await,
            Err(e) => eprintln!("fella-server: reading dropped shift {key}: {e}"),
        }
    }
}

/// A dropped shift, read from agent-shift's tables, with the wakes it was
/// answering.
async fn dropped(pool: &Pool, key: &str) -> Result<Work, Error> {
    let conn = pool.get().await?;
    let shift = conn
        .query_opt(
            "SELECT agent, lane, attempt FROM agent_shift.shifts WHERE id = $1",
            &[&key],
        )
        .await?;
    let (agent, lane, attempt) = match shift {
        Some(r) => (r.get(0), r.get(1), r.get(2)),
        None => (String::new(), String::new(), 0),
    };
    let asks = conn
        .query(
            "SELECT source, reason, dedup_key FROM agent_shift.wakes WHERE shift_id = $1 ORDER BY id",
            &[&key],
        )
        .await?
        .iter()
        .map(|r| Received {
            source: r.get(0),
            reason: r.get(1),
            key: r.get(2),
        })
        .collect();
    Ok(Work {
        key: key.to_string(),
        agent,
        lane,
        attempt,
        asks,
    })
}

/// How agent-shift runs: how many at once, how asks merge, how long a
/// worker holds work before another may take it over, and how often it
/// looks for work.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    pub places: Places,
    pub merge: Merge,
    pub lease: Duration,
    pub poll: Duration,
}

impl Settings {
    /// agent-shift's own lease and poll: 30 seconds and 1.
    pub fn new(places: Places, merge: Merge) -> Settings {
        Settings {
            places,
            merge,
            lease: Duration::from_secs(30),
            poll: Duration::from_secs(1),
        }
    }
}

/// agent-shift's runtime, as the server's [`Scheduler`].
pub struct AgentShift {
    runtime: agent_shift::Runtime<Bridge, Bridge>,
    pool: Pool,
}

impl AgentShift {
    /// Starts agent-shift's worker in this process, on the database at
    /// `database_url`, until `shutdown`, calling back into `worker`.
    pub async fn start(
        database_url: &str,
        pool: Pool,
        worker: Arc<dyn Worker>,
        settings: Settings,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> Result<Arc<dyn Scheduler>, Error> {
        let mut config = agent_shift::Config::new(database_url);
        config.merge_window = settings.merge.window;
        config.merge_limit = settings.merge.limit;
        config.max_shifts = settings.places.max_runs;
        config.agent_places = settings.places.per_agent;
        config.lease = settings.lease;
        config.poll = settings.poll;
        config.pool_size = 4;
        let bridge = Bridge {
            worker,
            pool: pool.clone(),
        };
        let runtime = agent_shift::Runtime::new(config, bridge.clone(), bridge)
            .await
            .map_err(shift_error)?;
        let running = runtime.clone();
        tokio::spawn(async move { running.run(shutdown).await });
        Ok(Arc::new(AgentShift { runtime, pool }))
    }
}

fn status_name(s: agent_shift::Status) -> &'static str {
    use agent_shift::Status;
    match s {
        Status::Running => "running",
        Status::Done => "done",
        Status::Failed => "failed",
        Status::Refused => "refused",
        Status::Deferred => "deferred",
        Status::Waiting => "waiting",
        Status::Cancelled => "cancelled",
    }
}

fn gate_name(g: agent_shift::GateAnswer) -> &'static str {
    use agent_shift::GateAnswer;
    match g {
        GateAnswer::Allow => "allow",
        GateAnswer::Refuse => "refuse",
        GateAnswer::Retry => "retry",
        GateAnswer::Error => "error",
    }
}

fn ask_record(w: agent_shift::WakeRecord) -> AskRecord {
    AskRecord {
        id: w.id,
        source: w.source,
        reason: w.reason,
        key: w.key,
        lane: w.lane,
        created_at: w.created_at,
        work: w.shift,
    }
}

impl Scheduler for AgentShift {
    fn set_limit<'a>(&'a self, key: &'a str, places: i32) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.runtime
                .set_limit(key, places)
                .await
                .map_err(shift_error)
        })
    }

    fn remove_limit<'a>(&'a self, key: &'a str) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(async move { self.runtime.remove_limit(key).await.map_err(shift_error) })
    }

    fn limits(&self) -> BoxFuture<'_, Result<Vec<KeyedLimit>, Error>> {
        Box::pin(async move {
            Ok(self
                .runtime
                .limits()
                .await
                .map_err(shift_error)?
                .into_iter()
                .map(|l| KeyedLimit {
                    key: l.key,
                    places: l.places,
                    running: l.running,
                })
                .collect())
        })
    }

    fn lanes<'a>(&'a self, agent: &'a str) -> BoxFuture<'a, Result<Vec<LaneState>, Error>> {
        Box::pin(async move {
            Ok(self
                .runtime
                .lanes(agent)
                .await
                .map_err(shift_error)?
                .into_iter()
                .map(|l| LaneState {
                    lane: l.lane,
                    running: l.running.is_some(),
                    waiting_for: l.waiting_for,
                })
                .collect())
        })
    }

    fn recheck<'a>(&'a self, agents: &'a [String]) -> BoxFuture<'a, Result<u64, Error>> {
        Box::pin(async move { self.runtime.recheck(agents).await.map_err(shift_error) })
    }

    fn work<'a>(
        &'a self,
        agent: &'a str,
        limit: i64,
    ) -> BoxFuture<'a, Result<Vec<WorkRecord>, Error>> {
        Box::pin(async move {
            Ok(self
                .runtime
                .shifts(agent, limit)
                .await
                .map_err(shift_error)?
                .into_iter()
                .map(|s| WorkRecord {
                    key: s.key,
                    agent: s.agent,
                    status: status_name(s.status).to_string(),
                    attempt: s.attempt,
                    gate: s.gate.map(|g| gate_name(g).to_string()),
                    gate_reason: s.gate_reason,
                    outcome: s.outcome,
                    wait_key: s.wait_key,
                    started_at: s.started_at,
                    ended_at: s.ended_at,
                    asks: s.wakes.into_iter().map(ask_record).collect(),
                })
                .collect())
        })
    }

    fn asks<'a>(
        &'a self,
        agent: &'a str,
        leave_out: &'a str,
        limit: i64,
    ) -> BoxFuture<'a, Result<Vec<AskRecord>, Error>> {
        Box::pin(async move {
            // Read here rather than through the runtime, so that those left
            // out do not crowd out the rest.
            let conn = self.pool.get().await?;
            Ok(conn
                .query(
                    "SELECT id, source, reason, dedup_key, created_at, shift_id, lane FROM agent_shift.wakes
                     WHERE agent = $1 AND source <> $2 ORDER BY id DESC LIMIT $3",
                    &[&agent, &leave_out, &limit],
                )
                .await?
                .iter()
                .map(|r| AskRecord {
                    id: r.get(0),
                    source: r.get(1),
                    reason: r.get(2),
                    key: r.get(3),
                    created_at: r.get(4),
                    work: r.get(5),
                    lane: r.get(6),
                })
                .collect())
        })
    }

    fn add_repeat<'a>(&'a self, r: &'a Repeat) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let s = agent_shift::Schedule::cron(&r.agent, &r.key, &r.cron, &r.time_zone)
                .backfill(agent_shift::Backfill::All)
                .reason(r.reason.clone());
            self.runtime.add_schedule(&s).await.map_err(shift_error)
        })
    }

    fn remove_repeat<'a>(
        &'a self,
        agent: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.runtime
                .remove_schedule(agent, key)
                .await
                .map(|_| ())
                .map_err(shift_error)
        })
    }

    fn next_repeat<'a>(
        &'a self,
        agent: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, Result<Option<SystemTime>, Error>> {
        Box::pin(async move {
            self.runtime
                .next_tick(agent, key)
                .await
                .map_err(shift_error)
        })
    }

    fn set_once<'a>(&'a self, o: &'a Once) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let t = agent_shift::Timer::new(&o.agent, &o.key, o.at)
                .reason(o.reason.clone())
                .lane(&o.lane);
            self.runtime.set_timer(&t).await.map_err(shift_error)
        })
    }

    fn remove_once<'a>(&'a self, agent: &'a str, key: &'a str) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            self.runtime
                .cancel_timer(agent, key)
                .await
                .map(|_| ())
                .map_err(shift_error)
        })
    }
}
