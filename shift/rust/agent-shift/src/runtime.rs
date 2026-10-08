//! The runtime: claims due agents, runs their shifts, records the outcomes.
//!
//! Everything durable is a row (RFC 0002). Each transition is one
//! transaction; a crash leaves the state before or after it, never between.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use serde_json::Value;
use tokio_postgres::NoTls;

use crate::hooks::{kill_point, no_heartbeat};
use crate::shift::{Executor, Outcome, ReceivedWake, Shift};
use crate::wake::{Merge, Wake, millis, wake};
use crate::{Error, schema};

/// Settings for a [`Runtime`]. [`Config::new`] gives the defaults; change
/// any field before passing it on.
#[derive(Clone, Debug)]
pub struct Config {
    /// The database, as a URL, connecting as the role the application runs as.
    pub database_url: String,
    /// How long to wait after an agent's latest wake before starting its
    /// shift. Default 5 seconds.
    pub merge_window: Duration,
    /// The latest a shift can start after the agent's first unanswered wake.
    /// Default 1 minute.
    pub merge_limit: Duration,
    /// The most shifts running at once, across every worker. Default 10.
    pub max_shifts: i64,
    /// How long a worker holds a shift without renewing it. Default 30 seconds.
    pub lease: Duration,
    /// How often a worker looks for work. Default 1 second.
    pub poll: Duration,
    /// The most connections this runtime opens. Default 16.
    pub pool_size: usize,
}

impl Config {
    pub fn new(database_url: &str) -> Config {
        Config {
            database_url: database_url.to_string(),
            merge_window: Duration::from_secs(5),
            merge_limit: Duration::from_secs(60),
            max_shifts: 10,
            lease: Duration::from_secs(30),
            poll: Duration::from_secs(1),
            pool_size: 16,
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
        if self.lease < Duration::from_millis(300) {
            return Err(Error::Invalid(
                "lease must be at least 300 milliseconds".into(),
            ));
        }
        Ok(())
    }
}

/// A shift this worker has claimed.
struct Claimed {
    id: String,
    agent: String,
    attempt: i32,
}

struct Inner<E> {
    pool: Pool,
    config: Config,
    executor: E,
    /// Keys of the shifts this worker is running. A worker never takes over
    /// one of its own: if its lease lapsed, another worker should.
    running: Mutex<HashSet<String>>,
}

/// Turns wakes into shifts. Cloning is cheap: clones share one pool, so a
/// clone can run shifts while another records wakes.
pub struct Runtime<E> {
    inner: Arc<Inner<E>>,
}

// Written out because a derived Clone would require E: Clone.
impl<E> Clone for Runtime<E> {
    fn clone(&self) -> Self {
        Runtime {
            inner: self.inner.clone(),
        }
    }
}

impl<E: Executor> Runtime<E> {
    /// Connects, and checks that the schema is installed at the version this
    /// release expects. Changes nothing in the database.
    pub async fn new(config: Config, executor: E) -> Result<Runtime<E>, Error> {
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
                executor,
                running: Mutex::new(HashSet::new()),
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

    /// Runs shifts until `shutdown` completes, then waits up to 10 seconds
    /// for the shifts in progress. A shift still running then is left to its
    /// lease, and another worker takes it over.
    pub async fn run(&self, shutdown: impl Future<Output = ()>) {
        // `pin!` lets the future be polled repeatedly by `select!` below.
        let mut shutdown = std::pin::pin!(shutdown);
        let mut tasks = tokio::task::JoinSet::new();
        loop {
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
            tokio::select! {
                _ = &mut shutdown => break,
                _ = tokio::time::sleep(self.inner.config.poll) => {}
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(10), async {
            while tasks.join_next().await.is_some() {}
        })
        .await;
    }

    /// Takes one shift to run, if there is one (T3 and T5 of RFC 0002).
    ///
    /// One claim at a time across every worker, under a transaction-scoped
    /// advisory lock: claims are short, and this keeps the cap and the
    /// one-shift-per-agent rule free of races.
    async fn claim(&self) -> Result<Option<Claimed>, Error> {
        let config = &self.inner.config;
        let lease = millis(config.lease);
        let mut conn = self.inner.pool.get().await?;
        let tx = conn.transaction().await?;
        tx.execute(
            "SELECT pg_advisory_xact_lock(hashtext('agent-shift claim'))",
            &[],
        )
        .await?;

        // T5: a running shift whose worker stopped renewing its lease is
        // taken over, on the next attempt. Not one this worker is running.
        let mine: Vec<String> = self.inner.running.lock().unwrap().iter().cloned().collect();
        if let Some(row) = tx
            .query_opt(
                "UPDATE agent_shift.shifts
                 SET attempt = attempt + 1, lease_until = clock_timestamp() + $1::bigint * interval '1 millisecond'
                 WHERE id = (SELECT id FROM agent_shift.shifts
                             WHERE status = 'running' AND lease_until < clock_timestamp()
                               AND id <> ALL($2)
                             ORDER BY lease_until LIMIT 1)
                 RETURNING id, agent, attempt",
                &[&lease, &mine],
            )
            .await?
        {
            tx.commit().await?;
            kill_point("after-claim");
            return Ok(Some(Claimed {
                id: row.get(0),
                agent: row.get(1),
                attempt: row.get(2),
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

        // T3: the agent due longest with no shift running. An agent whose
        // row a wake is still writing is locked, and skipped until it commits.
        let Some(row) = tx
            .query_opt(
                "SELECT a.id FROM agent_shift.agents a
                 WHERE a.due_at <= clock_timestamp() AND NOT a.paused
                   AND NOT EXISTS (SELECT 1 FROM agent_shift.shifts s WHERE s.agent = a.id AND s.status = 'running')
                 ORDER BY a.due_at LIMIT 1
                 FOR UPDATE SKIP LOCKED",
                &[],
            )
            .await?
        else {
            return Ok(None);
        };
        let agent: String = row.get(0);
        let id: String = tx
            .query_one(
                "INSERT INTO agent_shift.shifts (id, agent, status, lease_until)
                 VALUES (gen_random_uuid()::text, $1, 'running', clock_timestamp() + $2::bigint * interval '1 millisecond')
                 RETURNING id",
                &[&agent, &lease],
            )
            .await?
            .get(0);
        tx.execute(
            "UPDATE agent_shift.wakes SET shift_id = $2
             WHERE agent = $1 AND (shift_id IS NULL
                OR shift_id IN (SELECT id FROM agent_shift.shifts WHERE agent = $1 AND status = 'deferred'))",
            &[&agent, &id],
        )
        .await?;
        tx.execute(
            "UPDATE agent_shift.agents SET pending_since = NULL, due_at = NULL WHERE id = $1",
            &[&agent],
        )
        .await?;
        tx.commit().await?;
        kill_point("after-claim");
        Ok(Some(Claimed {
            id,
            agent,
            attempt: 1,
        }))
    }

    /// Runs a claimed shift, keeping its key in `running` while it does.
    async fn work(self, claimed: Claimed) {
        self.inner
            .running
            .lock()
            .unwrap()
            .insert(claimed.id.clone());
        let id = claimed.id.clone();
        self.clone().run_shift(claimed).await;
        self.inner.running.lock().unwrap().remove(&id);
    }

    /// Renews the shift's lease, calls the executor, records the outcome.
    async fn run_shift(self, claimed: Claimed) {
        let heartbeat = {
            let rt = self.clone();
            let (id, attempt) = (claimed.id.clone(), claimed.attempt);
            tokio::spawn(async move {
                if no_heartbeat() {
                    return;
                }
                loop {
                    tokio::time::sleep(rt.inner.config.lease / 3).await;
                    match rt.renew(&id, attempt).await {
                        Ok(true) => {}
                        Ok(false) => return, // no longer ours
                        Err(e) => eprintln!("agent-shift: renew {id}: {e}"),
                    }
                }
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
            attempt: claimed.attempt,
            wakes,
        };
        let (status, outcome) = match self.inner.executor.run(shift).await {
            Ok(Outcome::Done(v)) => ("done", v),
            Ok(Outcome::Failed(reason)) => ("failed", serde_json::json!({ "reason": reason })),
            Err(e) => ("failed", serde_json::json!({ "error": e })),
        };
        kill_point("after-run");

        // T8: record the outcome, retrying while the database is unreachable,
        // until it is recorded or another worker has taken the shift over.
        loop {
            match self
                .finish(&claimed.id, claimed.attempt, status, &outcome)
                .await
            {
                Ok(true) => break,
                Ok(false) => {
                    eprintln!(
                        "agent-shift: shift {} taken over by another worker; outcome dropped",
                        claimed.id
                    );
                    break;
                }
                Err(e) => {
                    eprintln!("agent-shift: finish {}: {e}; retrying", claimed.id);
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
        heartbeat.abort();
        kill_point("after-finish");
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

    /// Records how the shift ended, only if it is still this attempt's.
    async fn finish(
        &self,
        id: &str,
        attempt: i32,
        status: &str,
        outcome: &Value,
    ) -> Result<bool, Error> {
        let conn = self.inner.pool.get().await?;
        let n = conn
            .execute(
                "UPDATE agent_shift.shifts
                 SET status = $3, outcome = $4, ended_at = clock_timestamp(), lease_until = NULL
                 WHERE id = $1 AND attempt = $2 AND status = 'running'",
                &[&id, &attempt, &status, outcome],
            )
            .await?;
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
