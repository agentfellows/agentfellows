//! The runtime: claims due agents, runs their shifts, records the outcomes.
//!
//! Everything durable is a row (RFC 0002). Each transition is one
//! transaction; a crash leaves the state before or after it, never between.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use serde_json::{Value, json};
use tokio::sync::{Notify, oneshot};
use tokio_postgres::{AsyncMessage, NoTls};

use crate::clock::timestamp;
use crate::hooks::{kill_point, no_heartbeat};
use crate::limits::{Admitted, admit};
use crate::schedule::SelfLimits;
use crate::shift::{Decision, Executor, Gate, Outcome, ReceivedWake, Shift};
use crate::wait::{self, Delivery};
use crate::wake::{Merge, Wake, millis, notify, wake};
use crate::{Error, schema};

/// Settings for a [`Runtime`]. [`Config::new`] gives the defaults; change
/// any field before passing it on.
#[derive(Clone, Debug)]
pub struct Config {
    /// The database, as a URL, connecting as the role the application runs as.
    pub database_url: String,
    /// How long to wait after a lane's latest wake before starting its
    /// shift. Default 5 seconds.
    pub merge_window: Duration,
    /// The latest a shift can start after the lane's first unanswered wake.
    /// Default 1 minute.
    pub merge_limit: Duration,
    /// The most shifts running at once, across every worker. Default 10.
    pub max_shifts: i64,
    /// The most shifts running at once for one agent, across its lanes,
    /// unless a limit on its key `agent:<agent>` says otherwise
    /// ([`Runtime::set_limit`]). `None`, the default: only `max_shifts`.
    pub agent_places: Option<i64>,
    /// How long a worker holds a shift without renewing it. Default 30 seconds.
    pub lease: Duration,
    /// How often a worker looks for work. Default 1 second.
    pub poll: Duration,
    /// The most connections this runtime opens. Default 16.
    pub pool_size: usize,
    /// How old a schedule's tick may be when a worker sees it and still fire,
    /// for a schedule with [`crate::Backfill::Skip`]. Older ticks were missed
    /// while no worker ran, and are dropped. Default 1 minute.
    pub schedule_grace: Duration,
    /// The limits on timers and schedules agents set for themselves.
    pub self_limits: SelfLimits,
}

impl Config {
    pub fn new(database_url: &str) -> Config {
        Config {
            database_url: database_url.to_string(),
            merge_window: Duration::from_secs(5),
            merge_limit: Duration::from_secs(60),
            max_shifts: 10,
            agent_places: None,
            lease: Duration::from_secs(30),
            poll: Duration::from_secs(1),
            pool_size: 16,
            schedule_grace: Duration::from_secs(60),
            self_limits: SelfLimits::default(),
        }
    }

    fn validate(&self) -> Result<(), Error> {
        if self.merge_window.is_zero() || self.merge_limit < self.merge_window {
            return Err(Error::Invalid(
                "merge_window must be above zero and merge_limit at least merge_window".into(),
            ));
        }
        if self.max_shifts < 1 {
            return Err(Error::Invalid("max_shifts must be at least 1".into()));
        }
        if self.agent_places.is_some_and(|n| n < 1) {
            return Err(Error::Invalid("agent_places must be at least 1".into()));
        }
        if self.lease < Duration::from_millis(300) {
            return Err(Error::Invalid(
                "lease must be at least 300 milliseconds".into(),
            ));
        }
        Ok(())
    }
}

/// Takes the claim lock until the transaction ends. A claim and the clock's
/// promotion both hold it, so they never run at once.
pub(crate) async fn lock_claim(tx: &tokio_postgres::Transaction<'_>) -> Result<(), Error> {
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('agent-shift claim'))",
        &[],
    )
    .await?;
    Ok(())
}

/// The channel a cancel is announced on, with the shift's key.
pub(crate) const CANCEL_CHANNEL: &str = "agent_shift_cancel";

/// The channel workers listen on for anything that may make a shift due: the
/// payload names an agent, or a limit key.
pub(crate) const WAKE_CHANNEL: &str = "agent_shift";

/// The key of the timer a shift's [`Outcome::WaitUntil`] sets. One per
/// lane, so a later `WaitUntil` on the lane moves it; the agent's own lane
/// keeps the key it had before lanes.
fn wait_until_key(lane: &str) -> String {
    if lane.is_empty() {
        "agent-shift:wait-until".to_string()
    } else {
        format!("agent-shift:wait-until:{lane}")
    }
}

/// How a shift ends, as [`Runtime::finish`] records it.
enum Ending {
    /// A final status and the outcome kept on the record.
    Ended(&'static str, Value),
    /// Waiting for a signal.
    Signal {
        key: String,
        timeout_ms: Option<i64>,
    },
    /// Waiting until a time.
    Until { at: SystemTime, reason: Value },
}

/// A shift this worker has claimed.
struct Claimed {
    id: String,
    agent: String,
    lane: String,
    attempt: i32,
    /// The gate already allowed this shift, on an earlier attempt.
    allowed: bool,
}

pub(crate) struct Inner<G, E> {
    pub(crate) pool: Pool,
    pub(crate) config: Config,
    gate: G,
    executor: E,
    /// The shifts this worker is running, by key, each with a nudge that
    /// makes its heartbeat renew at once: a cancel notification uses it. A
    /// worker never takes over one of its own: if its lease lapsed, another
    /// worker should.
    running: Mutex<HashMap<String, Arc<Notify>>>,
    /// Woken by a notification from the database (a wake committed) or by
    /// a shift ending here, so the worker looks for work at once.
    notify: Notify,
}

/// Turns wakes into shifts. Cloning is cheap: clones share one pool, so a
/// clone can run shifts while another records wakes.
pub struct Runtime<G, E> {
    pub(crate) inner: Arc<Inner<G, E>>,
}

// Written out because a derived Clone would require G and E to be Clone.
impl<G, E> Clone for Runtime<G, E> {
    fn clone(&self) -> Self {
        Runtime {
            inner: self.inner.clone(),
        }
    }
}

impl<G: Gate, E: Executor> Runtime<G, E> {
    /// Connects, and checks that the schema is installed at the version this
    /// release expects. Changes nothing in the database.
    pub async fn new(config: Config, gate: G, executor: E) -> Result<Runtime<G, E>, Error> {
        config.validate()?;
        let pg: tokio_postgres::Config = config.database_url.parse()?;
        let manager = Manager::from_config(
            pg,
            NoTls,
            ManagerConfig {
                recycling_method: RecyclingMethod::Fast,
            },
        );
        let pool = Pool::builder(manager)
            .max_size(config.pool_size)
            .build()
            .map_err(|e| Error::Pool(e.to_string()))?;
        let conn = pool.get().await?;
        schema::check(&conn).await?;
        drop(conn);
        Ok(Runtime {
            inner: Arc::new(Inner {
                pool,
                config,
                gate,
                executor,
                running: Mutex::new(HashMap::new()),
                notify: Notify::new(),
            }),
        })
    }

    /// The merge settings, for [`crate::wake`] in the application's own transaction.
    pub fn merge(&self) -> Merge {
        Merge {
            window: self.inner.config.merge_window,
            limit: self.inner.config.merge_limit,
        }
    }

    /// Records a wake in a transaction of its own. To record it in the
    /// application's transaction instead, call [`crate::wake`].
    pub async fn wake(&self, w: &Wake) -> Result<bool, Error> {
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        // `&*tx`: the pool's transaction wraps tokio-postgres's; `*` reaches it.
        let added = wake(&*tx, &self.merge(), w).await?;
        tx.commit().await?;
        Ok(added)
    }

    /// Sends a signal in a transaction of its own: closes the open wait with
    /// this key and wakes its agent, or keeps the signal for a wait still to
    /// come. To send it in the application's transaction, call
    /// [`crate::signal`]. Whoever can make the application call this can
    /// answer the wait, so the application must check who is asking.
    pub async fn signal(&self, key: &str, payload: &Value) -> Result<Delivery, Error> {
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        let delivery = wait::signal(&tx, &self.merge(), key, payload).await?;
        tx.commit().await?;
        Ok(delivery)
    }

    /// Runs shifts until `shutdown` completes, then waits up to 10 seconds
    /// for the shifts in progress. A shift still running then is left to its
    /// lease, and another worker takes it over.
    pub async fn run(&self, shutdown: impl Future<Output = ()>) {
        // `pin!` lets the future be polled repeatedly by `select!` below.
        let mut shutdown = std::pin::pin!(shutdown);
        let mut tasks = tokio::task::JoinSet::new();
        let listener = tokio::spawn(self.clone().listen());
        loop {
            // T2 first, so that a timer or tick due now is claimed in this pass.
            if let Err(e) = self.promote().await {
                eprintln!("agent-shift: promote: {e}");
            }
            while tasks.len() < self.inner.config.max_shifts as usize {
                match self.claim().await {
                    Ok(Some(claimed)) => {
                        tasks.spawn(self.clone().work(claimed));
                    }
                    Ok(None) => break,
                    Err(e) => {
                        eprintln!("agent-shift: claim: {e}");
                        break;
                    }
                }
            }
            while tasks.try_join_next().is_some() {}
            // Sleep until the next lane is due, a notification arrives, or
            // the poll interval passes: whichever comes first. A lane due
            // already and still not claimed waits for a shift on it or a
            // place in a limit, and a shift ending wakes this loop; without
            // this, the loop would ask the database again at once, and
            // again, for as long as it waits.
            let wait = match self.next_due().await {
                Ok(Some(due)) if !due.is_zero() => due.min(self.inner.config.poll),
                _ => self.inner.config.poll,
            };
            tokio::select! {
                _ = &mut shutdown => break,
                _ = tokio::time::sleep(wait) => {}
                _ = self.inner.notify.notified() => {}
            }
        }
        listener.abort();
        let _ = tokio::time::timeout(Duration::from_secs(10), async {
            while tasks.join_next().await.is_some() {}
        })
        .await;
    }

    /// Takes one shift to run, if there is one (T3 and T5 of RFC 0002).
    ///
    /// One claim at a time across every worker, under a transaction-scoped
    /// advisory lock: claims are short, and this keeps the cap and the
    /// one-shift-per-lane rule free of races.
    async fn claim(&self) -> Result<Option<Claimed>, Error> {
        let config = &self.inner.config;
        let lease = millis(config.lease);
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        lock_claim(&tx).await?;

        // T5: a running shift whose worker stopped renewing its lease is
        // taken over, on the next attempt. Not one this worker is running.
        let mine: Vec<String> = self.inner.running.lock().unwrap().keys().cloned().collect();
        if let Some(row) = tx
            .query_opt(
                "UPDATE agent_shift.shifts
                 SET attempt = attempt + 1, lease_until = clock_timestamp() + $1::bigint * interval '1 millisecond'
                 WHERE id = (SELECT id FROM agent_shift.shifts
                             WHERE status = 'running' AND lease_until < clock_timestamp()
                               AND id <> ALL($2)
                             ORDER BY lease_until LIMIT 1)
                 RETURNING id, agent, attempt, gate_decision IS NOT DISTINCT FROM 'allow', lane",
                &[&lease, &mine],
            )
            .await?
        {
            tx.commit().await?;
            kill_point("after-claim");
            return Ok(Some(Claimed {
                id: row.get(0),
                agent: row.get(1),
                lane: row.get(4),
                attempt: row.get(2),
                allowed: row.get(3),
            }));
        }

        let running: i64 = tx
            .query_one(
                "SELECT count(*) FROM agent_shift.shifts WHERE status = 'running'",
                &[],
            )
            .await?
            .get(0);
        if running >= config.max_shifts {
            return Ok(None);
        }

        // T3: the most urgent due lane whose limits all have room (RFC 0003).
        let Some(Admitted {
            agent,
            lane,
            limits,
        }) = admit(&tx, config).await?
        else {
            // Kept: why the lanes passed over wait.
            tx.commit().await?;
            return Ok(None);
        };
        let id: String = tx
            .query_one(
                "INSERT INTO agent_shift.shifts (id, agent, lane, status, lease_until, limits)
                 VALUES (gen_random_uuid()::text, $1, $2, 'running', clock_timestamp() + $3::bigint * interval '1 millisecond', $4)
                 RETURNING id",
                &[&agent, &lane, &lease, &limits],
            )
            .await?
            .get(0);
        // The lane's unanswered wakes, and those of its shifts the gate put
        // off, which carry over to this one.
        tx.execute(
            "UPDATE agent_shift.wakes SET shift_id = $3
             WHERE agent = $1 AND lane = $2 AND (shift_id IS NULL
                OR shift_id IN (SELECT id FROM agent_shift.shifts
                                WHERE agent = $1 AND lane = $2 AND status = 'deferred'))",
            &[&agent, &lane, &id],
        )
        .await?;
        tx.execute(
            "UPDATE agent_shift.lanes SET pending_since = NULL, due_at = NULL, waiting_for = NULL
             WHERE agent = $1 AND lane = $2",
            &[&agent, &lane],
        )
        .await?;
        tx.commit().await?;
        kill_point("after-claim");
        Ok(Some(Claimed {
            id,
            agent,
            lane,
            attempt: 1,
            allowed: false,
        }))
    }

    /// Runs a claimed shift, keeping its key in `running` while it does.
    async fn work(self, claimed: Claimed) {
        let nudge = Arc::new(Notify::new());
        self.inner
            .running
            .lock()
            .unwrap()
            .insert(claimed.id.clone(), nudge.clone());
        let id = claimed.id.clone();
        self.clone().run_shift(claimed, nudge).await;
        self.inner.running.lock().unwrap().remove(&id);
        // The agent may have more wakes waiting, and a slot is free.
        self.inner.notify.notify_one();
    }

    /// Renews the shift's lease, calls the executor, records the outcome.
    async fn run_shift(self, claimed: Claimed, nudge: Arc<Notify>) {
        // The heartbeat renews the lease (T4) every third of a lease, or at
        // once when nudged. If the shift is no longer this attempt's (taken
        // over, or cancelled), or renewals have failed for a whole lease, it
        // says so through `lost`.
        let (lost_tx, mut lost) = oneshot::channel::<()>();
        let heartbeat = {
            let rt = self.clone();
            let (id, attempt) = (claimed.id.clone(), claimed.attempt);
            tokio::spawn(async move {
                if no_heartbeat() {
                    // Keep `lost_tx` alive, so `lost` does not read as lost.
                    std::future::pending::<()>().await;
                }
                let mut last_renewed = tokio::time::Instant::now();
                loop {
                    tokio::select! {
                        _ = tokio::time::sleep(rt.inner.config.lease / 3) => {}
                        _ = nudge.notified() => {}
                    }
                    match rt.renew(&id, attempt).await {
                        Ok(true) => last_renewed = tokio::time::Instant::now(),
                        Ok(false) => break,
                        Err(e) => {
                            eprintln!("agent-shift: renew {id}: {e}");
                            if last_renewed.elapsed() >= rt.inner.config.lease {
                                break;
                            }
                        }
                    }
                }
                let _ = lost_tx.send(());
            })
        };

        let wakes = match self.load_wakes(&claimed.id).await {
            Ok(w) => w,
            Err(e) => {
                // Leave it: the lease runs out and a worker tries again.
                eprintln!("agent-shift: shift {}: {e}", claimed.id);
                heartbeat.abort();
                return;
            }
        };
        let shift = Shift {
            key: claimed.id.clone(),
            agent: claimed.agent.clone(),
            lane: claimed.lane.clone(),
            attempt: claimed.attempt,
            wakes,
        };
        // T6, T7: ask the gate, unless it allowed this shift on an earlier
        // attempt. Anything but Allow ends the shift here.
        if !claimed.allowed {
            let decision = self.inner.gate.decide(&shift).await;
            let allowed = matches!(decision, Ok(Decision::Allow));
            let recorded = self
                .until_recorded("gate", &claimed.id, || {
                    self.record_gate(&claimed, &decision)
                })
                .await;
            kill_point("after-gate");
            if !recorded || !allowed {
                heartbeat.abort();
                return;
            }
        }

        // Run the executor, unless the shift stops being ours first. Then its
        // run is dropped, which cancels it, and the executor is told to stop
        // anything it started outside this process.
        let result = tokio::select! {
            result = self.inner.executor.run(shift) => result,
            Ok(()) = &mut lost => {
                eprintln!("agent-shift: shift {} is no longer this worker's; stopping its run", claimed.id);
                self.inner.executor.stop(&claimed.id).await;
                return;
            }
        };
        let ending = match result {
            Ok(Outcome::Done(v)) => Ending::Ended("done", v),
            Ok(Outcome::Failed(reason)) => Ending::Ended("failed", json!({ "reason": reason })),
            Ok(Outcome::WaitForSignal { key, timeout }) => Ending::Signal {
                key,
                timeout_ms: timeout.map(millis),
            },
            // A time the record cannot hold ends the shift failed: if
            // `finish` returned the error, `until_recorded` would retry it
            // for ever.
            Ok(Outcome::WaitUntil { at, reason }) => match timestamp(at) {
                Ok(_) => Ending::Until { at, reason },
                Err(e) => Ending::Ended("failed", json!({ "error": e.to_string() })),
            },
            Err(e) => Ending::Ended("failed", json!({ "error": e })),
        };
        kill_point("after-run");

        // T8 and T9: record the outcome, or the wait.
        self.until_recorded("outcome", &claimed.id, || self.finish(&claimed, &ending))
            .await;
        heartbeat.abort();
        kill_point("after-finish");
    }

    /// Follows the database's notifications and reconnects if the connection
    /// drops. A wake or a change to the clock wakes the run loop; a cancel
    /// nudges the heartbeat of the shift it names, if this worker runs it.
    /// The heartbeat's renewal then asks the database, so a notification
    /// anyone could send cannot stop a shift that was not cancelled.
    async fn listen(self) {
        loop {
            if let Err(e) = self.listen_once().await {
                eprintln!("agent-shift: listen: {e}");
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    async fn listen_once(&self) -> Result<(), Error> {
        let (client, mut connection) =
            tokio_postgres::connect(&self.inner.config.database_url, NoTls).await?;
        // Notifications arrive through the connection, which must be polled
        // for them; `poll_fn` turns its poll method into a future.
        let inner = self.inner.clone();
        let driver = tokio::spawn(async move {
            loop {
                match std::future::poll_fn(|cx| connection.poll_message(cx)).await {
                    Some(Ok(AsyncMessage::Notification(n))) if n.channel() == CANCEL_CHANNEL => {
                        if let Some(nudge) = inner.running.lock().unwrap().get(n.payload()) {
                            nudge.notify_one();
                        }
                    }
                    Some(Ok(AsyncMessage::Notification(_))) => inner.notify.notify_one(),
                    Some(Ok(_)) => {}
                    Some(Err(e)) => return Err(e),
                    None => return Ok(()),
                }
            }
        });
        client
            .batch_execute(&format!("LISTEN {WAKE_CHANNEL}; LISTEN {CANCEL_CHANNEL}"))
            .await?;
        let ended = driver.await;
        drop(client);
        match ended {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => Err(Error::Database(e)),
            Err(e) => Err(Error::Pool(format!("listener stopped: {e}"))),
        }
    }

    /// How long until the soonest agent is due, timer fires, schedule ticks,
    /// wait times out or running shift's lease runs out, if any is.
    async fn next_due(&self) -> Result<Option<Duration>, Error> {
        let conn = self.inner.pool.get().await?;
        let row = conn
            .query_one(
                "SELECT extract(epoch FROM least(
                     (SELECT min(l.due_at) FROM agent_shift.lanes l JOIN agent_shift.agents a ON a.id = l.agent
                      WHERE l.due_at IS NOT NULL AND NOT a.paused),
                     (SELECT min(lease_until) FROM agent_shift.shifts WHERE status = 'running'),
                     (SELECT min(fire_at) FROM agent_shift.timers),
                     (SELECT min(next_at) FROM agent_shift.schedules),
                     (SELECT min(timeout_at) FROM agent_shift.waits WHERE status = 'open')
                 ) - clock_timestamp())::float8",
                &[],
            )
            .await?;
        let seconds: Option<f64> = row.get(0);
        Ok(seconds.map(|s| Duration::from_secs_f64(s.max(0.0))))
    }

    /// Retries a record write while the database is unreachable, until it is
    /// written (true) or the shift is no longer this attempt's (false).
    async fn until_recorded<F, Fut>(&self, what: &str, id: &str, mut write: F) -> bool
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<bool, Error>>,
    {
        loop {
            match write().await {
                Ok(true) => return true,
                Ok(false) => {
                    eprintln!(
                        "agent-shift: shift {id} taken over by another worker; its {what} was dropped"
                    );
                    return false;
                }
                Err(e) => {
                    eprintln!("agent-shift: record {what} for {id}: {e}; retrying");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
    }

    /// T6 and T7: records the gate's answer, only if the shift is still this
    /// attempt's. A deferral also makes the lane due at the time given, in
    /// the same transaction, so that the lane's next shift starts then.
    async fn record_gate(
        &self,
        claimed: &Claimed,
        decision: &Result<Decision, String>,
    ) -> Result<bool, Error> {
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        let fence = "WHERE id = $1 AND attempt = $2 AND status = 'running'";
        let ended = "ended_at = clock_timestamp(), lease_until = NULL";
        let (id, attempt) = (&claimed.id, &claimed.attempt);
        let n = match decision {
            Ok(Decision::Allow) => {
                let sql = format!("UPDATE agent_shift.shifts SET gate_decision = 'allow' {fence}");
                tx.execute(&sql, &[id, attempt]).await?
            }
            Ok(Decision::Refuse { reason }) => {
                let sql = format!(
                    "UPDATE agent_shift.shifts SET status = 'refused', gate_decision = 'refuse',
                         gate_reason = $3, {ended} {fence}"
                );
                tx.execute(&sql, &[id, attempt, reason]).await?
            }
            Err(error) => {
                let sql = format!(
                    "UPDATE agent_shift.shifts SET status = 'failed', gate_decision = 'error',
                         gate_reason = $3, {ended} {fence}"
                );
                tx.execute(&sql, &[id, attempt, error]).await?
            }
            Ok(Decision::RetryAt { at, reason }) => {
                let at: &SystemTime = at;
                let sql = format!(
                    "UPDATE agent_shift.shifts SET status = 'deferred', gate_decision = 'retry',
                         gate_reason = $3, outcome = jsonb_build_object('retry_at', $4::timestamptz),
                         {ended} {fence}"
                );
                let n = tx.execute(&sql, &[id, attempt, reason, at]).await?;
                if n == 1 {
                    // Due at the retry time, unless something made it due sooner.
                    tx.execute(
                        "UPDATE agent_shift.lanes SET
                             pending_since = coalesce(pending_since, clock_timestamp()),
                             due_at = CASE WHEN due_at IS NULL OR due_at > $3 THEN $3 ELSE due_at END
                         WHERE agent = $1 AND lane = $2",
                        &[&claimed.agent, &claimed.lane, at],
                    )
                    .await?;
                }
                n
            }
        };
        tx.commit().await?;
        Ok(n == 1)
    }

    /// T4: moves the lease on, if the shift is still this attempt's.
    async fn renew(&self, id: &str, attempt: i32) -> Result<bool, Error> {
        let conn = self.inner.pool.get().await?;
        let n = conn
            .execute(
                "UPDATE agent_shift.shifts SET lease_until = clock_timestamp() + $3::bigint * interval '1 millisecond'
                 WHERE id = $1 AND attempt = $2 AND status = 'running'",
                &[&id, &attempt, &millis(self.inner.config.lease)],
            )
            .await?;
        Ok(n == 1)
    }

    /// T8 and T9: records how the shift ended, only if it is still this
    /// attempt's. A wait is opened, or a timer set, in the same transaction.
    async fn finish(&self, claimed: &Claimed, ending: &Ending) -> Result<bool, Error> {
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        let end = |status: &str, outcome: Value, wait_key: Option<String>| {
            let tx = &tx;
            let (id, attempt) = (claimed.id.clone(), claimed.attempt);
            let status = status.to_string();
            async move {
                tx.execute(
                    "UPDATE agent_shift.shifts
                     SET status = $3, outcome = $4, wait_key = $5, ended_at = clock_timestamp(), lease_until = NULL
                     WHERE id = $1 AND attempt = $2 AND status = 'running'",
                    &[&id, &attempt, &status, &outcome, &wait_key],
                )
                .await
            }
        };
        let n = match ending {
            Ending::Ended(status, outcome) => end(status, outcome.clone(), None).await?,
            Ending::Signal { key, timeout_ms } => {
                let mut n = end("waiting", json!({ "wait": key }), Some(key.clone())).await?;
                if n == 1 {
                    let opened = wait::open(
                        &tx,
                        &self.merge(),
                        &claimed.agent,
                        &claimed.lane,
                        &claimed.id,
                        key,
                        *timeout_ms,
                    )
                    .await?;
                    if !opened {
                        // Another agent waits on this key. The shift fails
                        // instead; its status was set in this transaction,
                        // so the fence is on 'waiting' now.
                        n = tx
                            .execute(
                                "UPDATE agent_shift.shifts SET status = 'failed', wait_key = NULL, outcome = $2
                                 WHERE id = $1 AND status = 'waiting'",
                                &[&claimed.id, &json!({ "error": format!("another agent already waits on {key:?}") })],
                            )
                            .await?;
                    }
                }
                n
            }
            Ending::Until { at, reason } => {
                let n = end(
                    "waiting",
                    json!({ "wait_until": timestamp(*at)?.to_string() }),
                    None,
                )
                .await?;
                if n == 1 {
                    tx.execute(
                        "INSERT INTO agent_shift.timers (agent, key, fire_at, source, reason, owner, lane)
                         VALUES ($1, $2, $3, 'timer', $4, 'app', $5)
                         ON CONFLICT (agent, key) DO UPDATE SET fire_at = excluded.fire_at, reason = excluded.reason",
                        &[&claimed.agent, &wait_until_key(&claimed.lane), at, reason, &claimed.lane],
                    )
                    .await?;
                    notify(&*tx, &claimed.agent).await?;
                }
                n
            }
        };
        tx.commit().await?;
        Ok(n == 1)
    }

    async fn load_wakes(&self, id: &str) -> Result<Vec<ReceivedWake>, Error> {
        let conn = self.inner.pool.get().await?;
        let rows = conn
            .query(
                "SELECT source, reason, dedup_key FROM agent_shift.wakes WHERE shift_id = $1 ORDER BY id",
                &[&id],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| ReceivedWake {
                source: r.get(0),
                reason: r.get(1),
                key: r.get(2),
            })
            .collect())
    }
}
