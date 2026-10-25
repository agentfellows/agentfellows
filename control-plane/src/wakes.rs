//! Wakes (RFC 0004, Delivery): an agent asked to run because something
//! happened, through agent-shift, which the server runs. A wake is written
//! in the transaction of the change it answers. agent-shift merges an
//! agent's wakes that arrive together into one shift, runs at most one
//! shift per agent at a time, and asks the [`Gatekeeper`] before each:
//! the agent's own pre-flight, as for every run. The [`Starter`] then asks
//! for the run and follows it to its end.
//!
//! An agent here is its member's id, unique across the server's projects,
//! so a shift needs no project of its own: it is the agent's.

use std::time::{Duration, SystemTime};

use agent_shift::{Decision, Executor, Gate, Merge, Outcome, Shift, Wake};
use chrono::Utc;
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::agents;
use crate::audit::{self, Actor, Entry};
use crate::budgets::label_ok;
use crate::runs;
use crate::wake_settings::{self, Held, WOKEN};

/// agent-shift's runtime with the server's gate and executor.
pub type Runtime = agent_shift::Runtime<Gatekeeper, Starter>;

/// An agent's wakes within five seconds of each other become one shift,
/// which waits at most a minute after its first.
pub const MERGE: Merge = Merge {
    window: Duration::from_secs(5),
    limit: Duration::from_secs(60),
};

/// How many shifts, so how many woken runs, at once across the server.
pub const MAX_SHIFTS: i64 = 8;

/// How long a woken run may take past its time limit before its shift
/// stops waiting for it.
const FOLLOW_MARGIN: Duration = Duration::from_secs(5 * 60);

/// Who asks for a woken run, in the audit chain and on the run.
pub fn actor() -> Actor {
    Actor {
        kind: "system".into(),
        id: "agent-shift".into(),
    }
}

/// A wake to send.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NewWake {
    pub agent_id: String,
    /// What the agent is to do, as a run's task.
    pub task: String,
    /// The run's labels, such as `story:42`.
    #[serde(default)]
    pub labels: Vec<String>,
    /// What the wake answers, such as `story:42:assigned`: a second wake
    /// with the same key, before the first is answered, wakes nothing more.
    #[serde(default)]
    pub key: Option<String>,
}

/// What a wake carries to its shift, in agent-shift's `reason`.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Reason {
    pub task: String,
    #[serde(default)]
    pub labels: Vec<String>,
    /// The escalation the agent is woken for, if it is one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub escalation_id: Option<String>,
}

/// Wakes an agent, in the caller's transaction, recorded as `agent.woken`
/// by `actor`. `source` says what kind of thing woke it, such as `api` or
/// `escalation`. Answers whether the wake was new: one with the same key
/// still waiting is not.
pub async fn wake(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    source: &str,
    w: &NewWake,
    escalation_id: Option<&str>,
) -> Result<bool, Error> {
    let task = w.task.trim();
    if task.is_empty() || task.chars().count() > 20_000 {
        return Err(Error::Invalid("a task is 1 to 20,000 characters".into()));
    }
    if w.labels.len() > 10 || !w.labels.iter().all(|l| label_ok(l)) {
        return Err(Error::Invalid(
            "a wake has at most 10 labels, each 1 to 100 lower-case letters, digits, :, _, . and -"
                .into(),
        ));
    }
    let agent = agents::get(tx, project_id, &w.agent_id).await?;
    let reason = Reason {
        task: task.to_string(),
        labels: w.labels.clone(),
        escalation_id: escalation_id.map(String::from),
    };
    let mut shift_wake = Wake::new(&agent.member.id, source)
        .reason(serde_json::to_value(&reason).map_err(|e| Error::Invalid(e.to_string()))?);
    if let Some(k) = &w.key {
        shift_wake = shift_wake.key(k);
    }
    let new = agent_shift::wake(tx, &MERGE, &shift_wake)
        .await
        .map_err(shift_error)?;
    if new {
        audit::append(
            tx,
            project_id,
            Entry {
                actor: actor.clone(),
                action: "agent.woken".into(),
                target_kind: "agent".into(),
                target_id: agent.member.id.clone(),
                data: audit::data(&json!({
                    "source": source, "key": w.key, "labels": w.labels,
                    "escalation_id": escalation_id,
                })),
            },
        )
        .await?;
    }
    Ok(new)
}

/// The project an agent belongs to.
async fn project_of<C: GenericClient>(c: &C, agent_id: &str) -> Result<String, Error> {
    c.query_opt(
        "SELECT project_id::text FROM agent_runtime.members WHERE id::text = $1 AND kind = 'agent'",
        &[&agent_id],
    )
    .await?
    .map(|r| r.get(0))
    .ok_or_else(|| Error::NotFound(format!("agent {agent_id}")))
}

/// A shift's wakes, as their reasons.
fn reasons(shift: &Shift) -> Vec<Reason> {
    shift
        .wakes
        .iter()
        .map(|w| serde_json::from_value(w.reason.clone()).unwrap_or_default())
        .collect()
}

/// The labels of a shift's wakes, each once, then [`WOKEN`], which the
/// project's caps count, and its own: at most 10.
fn labels_of(shift: &Shift, reasons: &[Reason]) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for l in reasons.iter().flat_map(|r| &r.labels) {
        if !labels.contains(l) && l != WOKEN && labels.len() < 8 {
            labels.push(l.clone());
        }
    }
    labels.push(WOKEN.to_string());
    labels.push(shift_label(&shift.key));
    labels
}

/// The label a shift's run carries, so a repeated attempt finds its run.
fn shift_label(key: &str) -> String {
    format!("shift:{key}")
}

/// One task for a shift: the wake's, or every wake's, numbered.
fn task_of(reasons: &[Reason]) -> String {
    match reasons {
        [one] => one.task.clone(),
        many => {
            let mut task = format!("You were woken for {} things:", many.len());
            for (i, r) in many.iter().enumerate() {
                task.push_str(&format!("\n\n{}. {}", i + 1, r.task));
            }
            task
        }
    }
}

/// The gate: the agent's pre-flight, as for every run, with the labels the
/// run would carry.
#[derive(Clone)]
pub struct Gatekeeper {
    pool: Pool,
}

impl Gate for Gatekeeper {
    async fn decide(&self, shift: &Shift) -> Result<Decision, String> {
        self.check(shift).await.map_err(|e| e.to_string())
    }
}

impl Gatekeeper {
    async fn check(&self, shift: &Shift) -> Result<Decision, Error> {
        let conn = self.pool.get().await?;
        let project_id = project_of(&**conn, &shift.agent).await?;
        let now = SystemTime::now();
        // The project's settings for woken work first (RFC 0006): off is
        // no, outside its hours or past a cap is not yet.
        match wake_settings::hold(&**conn, &project_id, now).await? {
            Some(Held::Off) => {
                return Ok(Decision::Refuse {
                    reason: "woken work is off".into(),
                });
            }
            Some(Held::Until { until, reason }) => {
                return Ok(Decision::RetryAt { at: until, reason });
            }
            Some(Held::Never(reason)) => return Ok(Decision::Refuse { reason }),
            None => {}
        }
        // An update is minutes long: asked again soon, the wakes kept.
        if runs::holds(&**conn, &project_id)
            .await?
            .iter()
            .any(|h| h.kind == "draining")
        {
            return Ok(Decision::RetryAt {
                at: now + Duration::from_secs(120),
                reason: "an update is on its way".into(),
            });
        }
        let agent = agents::get(&**conn, &project_id, &shift.agent).await?;
        let labels = labels_of(shift, &reasons(shift));
        let held = runs::preflight(&**conn, &project_id, &agent, &labels, Utc::now()).await?;
        drop(conn);
        Ok(match held {
            None => Decision::Allow,
            Some(reason) => {
                // An escalation this agent was woken for goes on to its next
                // target at once.
                let escalations: Vec<String> = reasons(shift)
                    .into_iter()
                    .filter_map(|r| r.escalation_id)
                    .collect();
                crate::escalations::refused(&self.pool, &escalations, &reason).await?;
                Decision::Refuse { reason }
            }
        })
    }
}

/// The executor: the run a shift's wakes ask for, followed to its end.
#[derive(Clone)]
pub struct Starter {
    pool: Pool,
}

impl Executor for Starter {
    async fn run(&self, shift: Shift) -> Result<Outcome, String> {
        self.run_shift(&shift).await.map_err(|e| e.to_string())
    }

    async fn stop(&self, key: &str) {
        if let Err(e) = self.stop_shift(key).await {
            eprintln!("fella-server: stopping shift {key}'s run: {e}");
        }
    }
}

impl Starter {
    async fn run_shift(&self, shift: &Shift) -> Result<Outcome, Error> {
        let reasons = reasons(shift);
        let labels = labels_of(shift, &reasons);
        let (project_id, run) = {
            let mut conn = self.pool.get().await?;
            let project_id = project_of(&**conn, &shift.agent).await?;
            // A repeated attempt follows the run the first one asked for.
            let earlier = runs::list(
                &**conn,
                &project_id,
                Some(&shift.agent),
                Some(&shift_label(&shift.key)),
                1,
            )
            .await?;
            let run = match earlier.into_iter().next() {
                Some(r) => r,
                None => {
                    let tx = conn.transaction().await?;
                    let r = runs::request(
                        &tx,
                        &actor(),
                        &project_id,
                        &shift.agent,
                        &task_of(&reasons),
                        &labels,
                        &runs::Limits::default(),
                    )
                    .await?;
                    tx.commit().await?;
                    r
                }
            };
            (project_id, run)
        };
        let limit = {
            let conn = self.pool.get().await?;
            let minutes = agents::get(&**conn, &project_id, &shift.agent)
                .await?
                .settings
                .run_minutes;
            Duration::from_secs(60 * minutes.max(1) as u64) + FOLLOW_MARGIN
        };
        let deadline = SystemTime::now() + limit;
        loop {
            let now = {
                let conn = self.pool.get().await?;
                runs::get(&**conn, &project_id, &run.id).await?
            };
            if now.status == "ended" {
                let outcome = now.outcome.clone().unwrap_or_default();
                let record = json!({ "run_id": now.id, "outcome": outcome, "reason": now.reason });
                return Ok(match outcome.as_str() {
                    "done" => Outcome::Done(record),
                    _ => Outcome::Failed(format!("the run ended {outcome}: {}", now.reason)),
                });
            }
            if SystemTime::now() >= deadline {
                return Ok(Outcome::Failed(format!(
                    "run {} did not end within its time limit",
                    now.id
                )));
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Stops the run of a shift agent-shift dropped.
    async fn stop_shift(&self, key: &str) -> Result<(), Error> {
        let mut conn = self.pool.get().await?;
        let row = conn
            .query_opt(
                "SELECT id::text, project_id::text FROM agent_runtime.runs
                 WHERE $1 = ANY(labels) AND status <> 'ended'",
                &[&shift_label(key)],
            )
            .await?;
        if let Some(r) = row {
            let (id, project): (String, String) = (r.get(0), r.get(1));
            let tx = conn.transaction().await?;
            runs::end(
                &tx,
                &actor(),
                &project,
                &id,
                "stopped",
                "its shift was dropped",
            )
            .await?;
            tx.commit().await?;
        }
        Ok(())
    }
}

/// Starts agent-shift's worker in this process, on the database at
/// `database_url`, until `shutdown`. The runtime answered reads its
/// records and controls agents.
pub async fn start(
    database_url: &str,
    pool: Pool,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<Runtime, Error> {
    let mut config = agent_shift::Config::new(database_url);
    config.merge_window = MERGE.window;
    config.merge_limit = MERGE.limit;
    config.max_shifts = MAX_SHIFTS;
    config.pool_size = 4;
    let runtime =
        agent_shift::Runtime::new(config, Gatekeeper { pool: pool.clone() }, Starter { pool })
            .await
            .map_err(shift_error)?;
    let worker = runtime.clone();
    tokio::spawn(async move { worker.run(shutdown).await });
    Ok(runtime)
}

/// agent-shift's error as the crate's.
pub(crate) fn shift_error(e: agent_shift::Error) -> Error {
    match e {
        agent_shift::Error::Database(e) => Error::Database(e),
        other => Error::Invalid(other.to_string()),
    }
}

/// A wake's reason, for code that reads agent-shift's records.
pub fn reason_of(value: &Value) -> Reason {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shift(tasks: &[(&str, &[&str])]) -> Shift {
        Shift {
            key: "4b1c".into(),
            agent: "a1".into(),
            attempt: 1,
            wakes: tasks
                .iter()
                .map(|(task, labels)| agent_shift::ReceivedWake {
                    source: "api".into(),
                    reason: json!({ "task": task, "labels": labels }),
                    key: None,
                })
                .collect(),
        }
    }

    #[test]
    fn one_wake_is_its_task_and_several_are_numbered() {
        let one = shift(&[("Draft the post.", &["story:1"])]);
        let r = reasons(&one);
        assert_eq!(task_of(&r), "Draft the post.");
        assert_eq!(labels_of(&one, &r), ["story:1", "woken", "shift:4b1c"]);

        let two = shift(&[
            ("Draft the post.", &["story:1"]),
            ("Answer Ben.", &["story:1", "chat"]),
        ]);
        let r = reasons(&two);
        assert_eq!(
            task_of(&r),
            "You were woken for 2 things:\n\n1. Draft the post.\n\n2. Answer Ben."
        );
        assert_eq!(
            labels_of(&two, &r),
            ["story:1", "chat", "woken", "shift:4b1c"]
        );
    }
}
