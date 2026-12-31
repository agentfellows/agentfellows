//! Wakes (RFC 0004, Delivery): an agent asked to run because something
//! happened, through agent-shift, which the server runs. A wake is written
//! in the transaction of the change it answers. agent-shift merges an
//! agent's wakes on one lane that arrive together into one shift, runs at
//! most one shift per lane at a time, and asks the [`Gatekeeper`] before each:
//! the agent's own pre-flight, as for every run. The [`Starter`] then asks
//! for the run and follows it to its end.
//!
//! An agent here is its member's id, unique across the server's projects,
//! so a shift needs no project of its own: it is the agent's.
//!
//! Every run is admitted here (RFC 0035). A wake names its lane, the piece
//! of the agent's work it belongs to, and agent-shift runs one shift per
//! lane, an agent's lanes side by side, under the limits each falls under:
//! its agent's, its project's and its model profile's ([`limits`]). A
//! run asked for directly is queued here
//! too, with [`queue`]: it waits, not admitted, until its lane's shift
//! admits it, and the shift follows it to its end.

use std::time::{Duration, SystemTime};

use std::sync::Arc;

use chrono::Utc;
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::agents;
use crate::audit::{self, Actor, Entry};
use crate::budgets::label_ok;
use crate::gojson;
use crate::limits;
use crate::outbound::Outbound;
use crate::runs;
pub use crate::scheduler::Places;
use crate::scheduler::{
    AgentShift, Ask, AskRecord, BoxFuture, Ended, Merge, Received, Scheduler, Verdict, Work,
    WorkRecord, Worker,
};
use crate::shift_hook::{self, PreparedRun};
use crate::waits;
use crate::wake_settings::{self, Held, WOKEN};

/// The scheduler the server runs beside, agent-shift's unless another is
/// built (RFC 0037).
pub type Runtime = Arc<dyn Scheduler>;

/// An agent's wakes within five seconds of each other become one shift,
/// which waits at most a minute after its first.
pub const MERGE: Merge = Merge {
    window: Duration::from_secs(5),
    limit: Duration::from_secs(60),
};

/// How long this process's wakes wait to merge into one shift, and how
/// often its scheduler looks for work that is due: [`MERGE`] and once a
/// second, unless [`set_timing`] changed them before the scheduler started.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Timing {
    pub merge: Merge,
    pub poll: Duration,
}

impl Default for Timing {
    fn default() -> Timing {
        Timing {
            merge: MERGE,
            poll: Duration::from_secs(1),
        }
    }
}

/// The timing set for this process, once. `OnceLock` holds a value set at
/// most once and read from any thread afterwards.
static TIMING: std::sync::OnceLock<Timing> = std::sync::OnceLock::new();

/// Sets this process's wake timing, before the scheduler starts. A test
/// harness shortens it so that work it wakes need not wait seconds before
/// it starts. Only the first call counts: answers whether this one did.
pub fn set_timing(timing: Timing) -> bool {
    TIMING.set(timing).is_ok()
}

/// This process's wake timing: the one set, or the default.
pub fn timing() -> Timing {
    TIMING.get().copied().unwrap_or_default()
}

/// A run asked for directly is not merged with others: its shift is due
/// at once.
const ADMIT: Merge = Merge {
    window: Duration::from_millis(1),
    limit: Duration::from_millis(1),
};

/// How many runs at once across the server, and for one agent, unless the
/// server is started with others ([`Places`]).
pub const MAX_SHIFTS: i64 = 16;

/// How urgent a lane is when the caller does not say: a person waits on
/// it, such as in a room or a conversation.
pub const PERSON_WAITING: i16 = 3;

/// The source of a wake that admits a run asked for directly.
const ADMIT_SOURCE: &str = "run";

/// How much further back shifts are read, so that those that only admitted
/// runs, which are not listed, do not crowd out the rest.
const ADMITTED_READ: i64 = 5;

/// Whether a shift did nothing but admit runs asked for directly.
fn only_admits(s: &WorkRecord) -> bool {
    !s.asks.is_empty() && s.asks.iter().all(|w| w.source == ADMIT_SOURCE)
}

impl Default for Places {
    fn default() -> Places {
        Places {
            max_runs: MAX_SHIFTS,
            per_agent: None,
        }
    }
}

/// The limit every run of a project falls under, so an application can
/// hold its project to so many at once.
pub fn project_key(project_id: &str) -> String {
    format!("project:{project_id}")
}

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
    /// What the agent is to do, as a run's task; none when it prepares.
    #[serde(default)]
    pub task: String,
    /// The run's labels, such as `story:42`.
    #[serde(default)]
    pub labels: Vec<String>,
    /// What the wake answers, such as `story:42:assigned`: a second wake
    /// with the same key wakes nothing more, then or later: a key names one event.
    #[serde(default)]
    pub key: Option<String>,
    /// In place of a task: the application is asked at shift time what to
    /// run (RFC 0006), and given `data`.
    #[serde(default)]
    pub prepare: bool,
    #[serde(default)]
    pub data: Value,
    /// A person waits on this wake, as they wait on a room's answer: its
    /// shift is not held by the hours for woken work, which are for work
    /// the agents do on their own. The switch and the caps still hold it.
    #[serde(default)]
    pub present: bool,
    /// The piece of the agent's work it belongs to, such as `routine:7`
    /// (RFC 0035): one run at a time per lane, an agent's lanes side by
    /// side. None: the agent's own lane, one at a time as before lanes.
    #[serde(default)]
    pub lane: Option<String>,
    /// How urgent its lane is: higher starts first when places are short.
    /// None keeps the lane's; a person waiting makes it at least
    /// [`PERSON_WAITING`].
    #[serde(default)]
    pub priority: Option<i16>,
    /// It continues work a person or an application asked for directly,
    /// as a child's end waking its parent's agent does (RFC 0044): the
    /// settings for woken work do not hold it and its run is not counted
    /// as woken work. Set by the server alone, never by a caller.
    #[serde(skip)]
    pub direct: bool,
    /// Its task may hold what another run read from outside, so its run is
    /// marked (RFC 0050). Set by the server alone, never by a caller.
    #[serde(skip)]
    pub outside: bool,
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
    /// The application decides at shift time what to run (RFC 0006).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prepare: bool,
    /// The application's own, given back to it at shift time.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
    /// A person waits on it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub present: bool,
    /// It continues work asked for directly ([`NewWake::direct`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
    /// Its task may hold outside content ([`NewWake::outside`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outside: bool,
    /// A run asked for directly that this wake admits (RFC 0035).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admit: Option<String>,
    /// The project's wait this wake opens (RFC 0038): its shift runs
    /// nothing and ends waiting for the wait's signal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait: Option<String>,
}

/// Wakes an agent, in the caller's transaction, recorded as `agent.woken`
/// by `actor`. `source` says what kind of thing woke it, such as `api` or
/// `escalation`. Answers whether the wake was new: one with a key
/// already used is not.
pub async fn wake(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    source: &str,
    w: &NewWake,
    escalation_id: Option<&str>,
) -> Result<bool, Error> {
    let task = w.task.trim();
    if w.prepare {
        if !task.is_empty() {
            return Err(Error::Invalid(
                "a wake has a task, or prepares its shift: one of the two".into(),
            ));
        }
    } else if task.is_empty() || task.chars().count() > 20_000 {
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
        prepare: w.prepare,
        data: w.data.clone(),
        present: w.present,
        direct: w.direct,
        outside: w.outside,
        admit: None,
        wait: None,
    };
    let lane = match &w.lane {
        Some(l) if !lane_ok(l) => return Err(Error::Invalid(LANE_RULE.into())),
        Some(l) => l.clone(),
        None => String::new(),
    };
    let priority = match (w.priority, w.present) {
        (Some(p), true) => Some(p.max(PERSON_WAITING)),
        (None, true) => Some(PERSON_WAITING),
        (p, false) => p,
    };
    // The model is chosen when the run is asked for; the agent's own is
    // the one it will use unless the application prepares another.
    let (_, profile, _) = runs::model_of(tx, project_id, &agent, None).await?;
    let keys = limits::keys_of(project_id, profile.as_deref());
    let ask = Ask {
        agent: agent.member.id.clone(),
        source: source.to_string(),
        reason: serde_json::to_value(&reason).map_err(|e| Error::Invalid(e.to_string()))?,
        key: w.key.clone(),
        lane,
        limits: keys,
        priority,
        merge: timing().merge,
    };
    let new = crate::scheduler::intake().ask(tx, &ask).await?;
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

/// What a lane may be: 1 to 100 lower-case letters, digits, `:`, `_`, `.`
/// and `-`, as a label.
const LANE_RULE: &str =
    "a lane is 1 to 100 lower-case letters, digits, :, _, . and -, such as chat:42";

fn lane_ok(lane: &str) -> bool {
    label_ok(lane)
}

/// Queues a run asked for directly behind its lane (RFC 0035), in the
/// transaction that asked for it: the run stays queued, not admitted, until
/// agent-shift starts its lane's shift, under the agent's and the project's
/// limits, the most urgent lane first. A run with no lane has one of its
/// own, `run:<id>`, so it waits for no other run, only for a place. A run
/// already blocked is left as it is.
pub async fn queue(
    tx: &Transaction<'_>,
    run: &runs::Run,
    lane: Option<&str>,
    priority: Option<i16>,
) -> Result<(), Error> {
    if run.status != "queued" {
        return Ok(());
    }
    let lane = match lane {
        Some(l) if !lane_ok(l) => return Err(Error::Invalid(LANE_RULE.into())),
        Some(l) => l.to_string(),
        None => format!("run:{}", run.id),
    };
    tx.execute(
        "UPDATE agent_runtime.runs SET admitted = false, lane = $2 WHERE id::text = $1",
        &[&run.id, &lane],
    )
    .await?;
    let reason = Reason {
        admit: Some(run.id.clone()),
        ..Reason::default()
    };
    let ask = Ask {
        agent: run.agent_id.clone(),
        source: ADMIT_SOURCE.to_string(),
        reason: serde_json::to_value(&reason).map_err(|e| Error::Invalid(e.to_string()))?,
        key: Some(format!("run:{}", run.id)),
        lane,
        limits: limits::keys_of(&run.project_id, run.profile_id.as_deref()),
        priority,
        merge: ADMIT,
    };
    crate::scheduler::intake().ask(tx, &ask).await?;
    Ok(())
}

/// The project an agent belongs to.
pub(crate) async fn project_of<C: GenericClient>(c: &C, agent_id: &str) -> Result<String, Error> {
    c.query_opt(
        "SELECT project_id::text FROM agent_runtime.members WHERE id::text = $1 AND kind = 'agent'
           AND deleted_at IS NULL",
        &[&agent_id],
    )
    .await?
    .map(|r| r.get(0))
    .ok_or_else(|| Error::NotFound(format!("agent {agent_id}")))
}

/// A shift's wakes, as their reasons.
fn reasons(shift: &Work) -> Vec<Reason> {
    shift
        .asks
        .iter()
        .map(|w| serde_json::from_value(w.reason.clone()).unwrap_or_default())
        .collect()
}

/// Whether a shift's wakes are woken work, which the project's settings
/// for it hold and its caps count: all but a shift whose every wake
/// continues work asked for directly.
fn woken_work(reasons: &[Reason]) -> bool {
    reasons.is_empty() || !reasons.iter().all(|r| r.direct)
}

/// The labels of a shift's wakes, each once, then [`WOKEN`] when it is
/// woken work, which the project's caps count, and its own: at most 10.
fn labels_of(shift: &Work, reasons: &[Reason]) -> Vec<String> {
    let mut labels: Vec<String> = Vec::new();
    for l in reasons.iter().flat_map(|r| &r.labels) {
        if !labels.contains(l) && l != WOKEN && labels.len() < 8 {
            labels.push(l.clone());
        }
    }
    if woken_work(reasons) {
        labels.push(WOKEN.to_string());
    }
    labels.push(shift_label(&shift.key));
    labels
}

/// The label a shift's run carries, so a repeated attempt finds its run.
fn shift_label(key: &str) -> String {
    format!("shift:{key}")
}

/// The label of a shift's `i`th run: the shift's own for the first, then
/// numbered.
fn run_label(key: &str, i: usize) -> String {
    match i {
        0 => shift_label(key),
        n => format!("{}.{n}", shift_label(key)),
    }
}

/// The task a shift's work began with, when it goes on from an earlier
/// run: each wake's `goal`, set by [`runs::go_on`], when they all carry
/// the same one. Wakes for different work leave it unset, and the run's
/// own task is then its goal.
fn goal_of(reasons: &[Reason]) -> Option<String> {
    let first = reasons.first()?.data.get("goal")?.as_str()?;
    reasons
        .iter()
        .all(|r| r.data.get("goal").and_then(|g| g.as_str()) == Some(first))
        .then(|| first.to_string())
}

/// One task for a shift: the wake's, or every wake's, numbered.
fn task_of(reasons: &[Reason]) -> String {
    // Wakes asking the same thing, such as a room's messages that came
    // together, are one thing to do (RFC 0021).
    let mut distinct: Vec<&Reason> = Vec::new();
    for r in reasons {
        if !distinct.iter().any(|d| d.task == r.task) {
            distinct.push(r);
        }
    }
    match distinct.as_slice() {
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
    /// Rooms (RFC 0021), told when an agent woken in one cannot answer.
    post: Option<agent_post::store::Store>,
}

impl Gatekeeper {
    async fn decide(&self, shift: &Work) -> Result<Verdict, String> {
        let decision = self.check(shift).await.map_err(|e| e.to_string())?;
        // A run asked for directly whose shift is refused ends blocked, so
        // it never waits for a shift that will not come.
        if let Verdict::Refuse { reason } = &decision {
            refuse_admitted(&self.pool, shift, reason)
                .await
                .map_err(|e| e.to_string())?;
        }
        // Whoever said something in a room hears at once why an agent there
        // is not answering, rather than seeing nothing.
        let reason = match &decision {
            Verdict::Refuse { reason } | Verdict::RetryAt { reason, .. } => Some(reason),
            _ => None,
        };
        if let (Some(post), Some(reason)) = (&self.post, reason)
            && let Err(e) = crate::rooms::held(post, &self.pool, shift, reason).await
        {
            eprintln!(
                "fella-server: telling shift {}'s rooms it waits: {e}",
                shift.key
            );
        }
        // A brief is told too (RFC 0025).
        if let Some(reason) = reason {
            for r in reasons(shift) {
                if let Err(e) = crate::briefs::held(&self.pool, &r.labels, reason).await {
                    eprintln!(
                        "fella-server: telling shift {}'s brief it waits: {e}",
                        shift.key
                    );
                }
            }
        }
        Ok(decision)
    }
}

impl Gatekeeper {
    async fn check(&self, shift: &Work) -> Result<Verdict, Error> {
        // Nothing left to ask for, as a removed wait's signal, or only waits
        // to open, which run nothing: no pre-flight to hear.
        if shift.asks.is_empty() || reasons(shift).iter().all(|r| r.wait.is_some()) {
            return Ok(Verdict::Allow);
        }
        let conn = self.pool.get().await?;
        let project_id = project_of(&**conn, &shift.agent).await?;
        let now = SystemTime::now();
        // Runs asked for directly passed their pre-flight when they were
        // asked for, and are not woken work: only an update on its way
        // holds them. The kill switch ends them where they wait.
        if reasons(shift).iter().all(|r| r.admit.is_some()) {
            let draining = runs::holds(&**conn, &project_id)
                .await?
                .iter()
                .any(|h| h.kind == "draining");
            return Ok(if draining {
                Verdict::RetryAt {
                    at: now + Duration::from_secs(120),
                    reason: "an update is on its way".into(),
                }
            } else {
                Verdict::Allow
            });
        }
        // A person waits on a shift that only answers them in rooms, or
        // on one with a wake sent as theirs: the shift is one run, so the
        // agent's other wakes waiting with it go too.
        let present = (!shift.asks.is_empty()
            && shift
                .asks
                .iter()
                .all(|w| w.source == crate::rooms::SOURCE || crate::briefs::is_source(&w.source)))
            || reasons(shift).iter().any(|r| r.present);
        // The project's settings for woken work first (RFC 0006): off is
        // no, outside its hours or past a cap is not yet. Work asked for
        // directly, carried on by a wake, is not woken work.
        let held = if woken_work(&reasons(shift)) {
            wake_settings::hold(&**conn, &project_id, now, present).await?
        } else {
            None
        };
        match held {
            Some(Held::Off) => {
                return Ok(Verdict::Refuse {
                    reason: "woken work is off".into(),
                });
            }
            Some(Held::Until { until, reason }) => {
                return Ok(Verdict::RetryAt { at: until, reason });
            }
            Some(Held::Never(reason)) => return Ok(Verdict::Refuse { reason }),
            None => {}
        }
        // An update is minutes long: asked again soon, the wakes kept.
        if runs::holds(&**conn, &project_id)
            .await?
            .iter()
            .any(|h| h.kind == "draining")
        {
            return Ok(Verdict::RetryAt {
                at: now + Duration::from_secs(120),
                reason: "an update is on its way".into(),
            });
        }
        let agent = agents::get(&**conn, &project_id, &shift.agent).await?;
        let labels = labels_of(shift, &reasons(shift));
        let held = runs::preflight(&**conn, &project_id, &agent, &labels, Utc::now()).await?;
        drop(conn);
        Ok(match held {
            None => Verdict::Allow,
            Some(reason) => {
                // An escalation this agent was woken for goes on to its next
                // target at once.
                let escalations: Vec<String> = reasons(shift)
                    .into_iter()
                    .filter_map(|r| r.escalation_id)
                    .collect();
                crate::escalations::refused(&self.pool, &escalations, &reason).await?;
                Verdict::Refuse { reason }
            }
        })
    }
}

/// The executor: the run a shift's wakes ask for, followed to its end.
#[derive(Clone)]
pub struct Starter {
    pool: Pool,
    /// What the shift hook is called with.
    http: Outbound,
    /// Rooms (RFC 0021), where a room run's answer is said.
    post: Option<agent_post::store::Store>,
}

/// The server's side of the scheduler: the gate, then the runs.
#[derive(Clone)]
pub struct ServerWorker {
    gate: Gatekeeper,
    starter: Starter,
}

impl Worker for ServerWorker {
    fn decide<'a>(&'a self, work: &'a Work) -> BoxFuture<'a, Result<Verdict, String>> {
        Box::pin(async move {
            // A wait's signal or timeout is decided as what the wait asks.
            let work = waits::resolve(&self.gate.pool, work, false)
                .await
                .map_err(|e| e.to_string())?;
            self.gate.decide(&work).await
        })
    }

    fn run(&self, work: Work) -> BoxFuture<'_, Result<Ended, String>> {
        Box::pin(async move {
            let work = waits::resolve(&self.starter.pool, &work, true)
                .await
                .map_err(|e| e.to_string())?;
            self.starter
                .run_shift(&work)
                .await
                .map_err(|e| e.to_string())
        })
    }

    fn stop<'a>(&'a self, work: &'a Work) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            if let Err(e) = self.starter.stop_shift(work).await {
                eprintln!("fella-server: stopping shift {}'s run: {e}", work.key);
            }
        })
    }
}

impl Starter {
    /// The runs a shift asks for, each followed to its end before the next:
    /// one with its wakes' tasks, or, when a wake prepares, those the
    /// application's shift hook answers.
    async fn run_shift(&self, shift: &Work) -> Result<Ended, Error> {
        let all = reasons(shift);
        let (project_id, opens) = {
            let conn = self.pool.get().await?;
            let project_id = project_of(&**conn, &shift.agent).await?;
            let opens = waits::opened_by(&**conn, &project_id, &all).await?;
            (project_id, opens)
        };
        let ended = self.run_wakes(shift, &project_id, all).await?;
        // A shift that opens a wait ends waiting for its signal (RFC 0038).
        Ok(match opens {
            Some((key, timeout)) => Ended::Wait { key, timeout },
            None => ended,
        })
    }

    /// The runs a shift's wakes ask for, followed to their end.
    async fn run_wakes(
        &self,
        shift: &Work,
        project_id: &str,
        all: Vec<Reason>,
    ) -> Result<Ended, Error> {
        let project_id = project_id.to_string();
        let mut ran: Vec<Value> = Vec::new();
        let mut all_done = true;
        // Runs asked for directly on this lane, admitted one after another
        // in the order they were asked for, each followed to its end.
        for id in all.iter().filter_map(|r| r.admit.as_deref()) {
            let run = self.admit(&project_id, &shift.agent, id).await?;
            let outcome = run.outcome.clone().unwrap_or_default();
            all_done &= outcome == runs::outcome::DONE;
            ran.push(json!({ "run_id": run.id, "outcome": outcome, "reason": run.reason }));
        }
        // The wakes that ask for work of their own.
        let (wakes, reasons): (Vec<&Received>, Vec<Reason>) = shift
            .asks
            .iter()
            .zip(all)
            .filter(|(_, r)| r.admit.is_none() && r.wait.is_none())
            .unzip();
        if reasons.is_empty() {
            let record = json!({ "runs": ran });
            return Ok(if all_done {
                Ended::Done(record)
            } else {
                Ended::Failed(format!("a run did not end done: {record}"))
            });
        }
        let planned: Vec<PreparedRun> = if reasons.iter().any(|r| r.prepare) {
            let wakes: Vec<Value> = wakes
                .iter()
                .zip(&reasons)
                .map(|(w, r)| {
                    json!({
                        "source": w.source, "key": w.key, "task": r.task, "labels": r.labels,
                        "prepare": r.prepare, "data": r.data, "escalation_id": r.escalation_id,
                    })
                })
                .collect();
            let body = json!({
                "shift": shift.key, "attempt": shift.attempt, "agent_id": shift.agent,
                "project_id": project_id, "wakes": wakes,
            });
            let answer = shift_hook::prepare(&self.pool, &self.http, &project_id, body).await?;
            if let Some(why) = answer.skip {
                return Ok(Ended::Done(json!({ "skipped": why })));
            }
            answer.runs
        } else {
            vec![PreparedRun {
                task: task_of(&reasons),
                labels: Vec::new(),
                budget_usd: None,
                tier: None,
                tools: None,
                skills: None,
            }]
        };
        for (i, p) in planned.iter().enumerate() {
            // A plain shift's run carries its wakes' labels; a prepared
            // one, those the application gave it.
            let mut labels = if p.labels.is_empty() && i == 0 && !reasons.iter().any(|r| r.prepare)
            {
                labels_of(shift, &reasons)
            } else {
                let mut l: Vec<String> = p
                    .labels
                    .iter()
                    .filter(|l| *l != WOKEN)
                    .take(8)
                    .cloned()
                    .collect();
                if woken_work(&reasons) {
                    l.push(WOKEN.to_string());
                }
                l
            };
            let own = run_label(&shift.key, i);
            labels.retain(|l| *l != shift_label(&shift.key));
            labels.push(own.clone());
            let run = self
                .run_one(&project_id, shift, p, &labels, &own, &reasons)
                .await?;
            // A brief's piece left open by a run that ended takes its
            // answer, or is marked as one it could not do (RFC 0025).
            if let Err(e) = crate::briefs::run_ended(&self.pool, &run).await {
                eprintln!("fella-server: run {}'s brief: {e}", run.id);
            }
            // A room run's answer is said in the room, as the agent.
            if let Some(post) = &self.post
                && let Err(e) = crate::rooms::answered(post, &self.pool, &run).await
            {
                eprintln!(
                    "fella-server: saying run {}'s answer in its room: {e}",
                    run.id
                );
            }
            let outcome = run.outcome.clone().unwrap_or_default();
            all_done &= outcome == runs::outcome::DONE;
            ran.push(json!({ "run_id": run.id, "outcome": outcome, "reason": run.reason }));
        }
        let record = json!({ "runs": ran });
        Ok(if all_done {
            Ended::Done(record)
        } else {
            Ended::Failed(format!("a run did not end done: {record}"))
        })
    }

    /// One of a shift's runs, asked for unless an earlier attempt did, and
    /// followed to its end.
    async fn run_one(
        &self,
        project_id: &str,
        shift: &Work,
        p: &PreparedRun,
        labels: &[String],
        own: &str,
        reasons: &[Reason],
    ) -> Result<runs::Run, Error> {
        let run = {
            let mut conn = self.pool.get().await?;
            // A repeated attempt follows the run the first one asked for.
            let earlier =
                runs::list(&**conn, project_id, Some(&shift.agent), Some(own), None, 1).await?;
            match earlier.into_iter().next() {
                Some(r) => r,
                None => {
                    let tx = conn.transaction().await?;
                    let r = runs::request(
                        &tx,
                        &actor(),
                        project_id,
                        &shift.agent,
                        &p.task,
                        labels,
                        &runs::Limits {
                            tier: p.tier,
                            budget_usd: p.budget_usd,
                            tools: p.tools.clone(),
                            skills: p.skills.clone(),
                            ..Default::default()
                        },
                        &[],
                        None,
                    )
                    .await?;
                    // What the wakes carry to the run: whether its task may
                    // hold outside content, and the task its work began with.
                    if reasons.iter().any(|r| r.outside) {
                        crate::memory::mark_task_outside(&*tx, &r.id).await?;
                    }
                    if let Some(goal) = goal_of(reasons) {
                        runs::set_goal(&*tx, &r.id, &goal).await?;
                    }
                    tx.commit().await?;
                    r
                }
            }
        };
        self.follow(project_id, &shift.agent, &run.id).await
    }

    /// Admits a run asked for directly (RFC 0035): the worker may now start
    /// it. A repeated attempt finds it admitted, or ended, and follows it.
    async fn admit(&self, project_id: &str, agent: &str, id: &str) -> Result<runs::Run, Error> {
        {
            let conn = self.pool.get().await?;
            conn.execute(
                "UPDATE agent_runtime.runs SET admitted = true
                 WHERE id::text = $1 AND project_id::text = $2 AND NOT admitted",
                &[&id, &project_id],
            )
            .await?;
        }
        self.follow(project_id, agent, id).await
    }

    /// Follows a run to its end, for as long as its agent's time limit and
    /// a margin.
    async fn follow(&self, project_id: &str, agent: &str, id: &str) -> Result<runs::Run, Error> {
        let limit = {
            let conn = self.pool.get().await?;
            let minutes = agents::get(&**conn, project_id, agent)
                .await?
                .settings
                .run_minutes;
            Duration::from_secs(60 * minutes.max(1) as u64) + FOLLOW_MARGIN
        };
        let deadline = SystemTime::now() + limit;
        loop {
            let now = {
                let conn = self.pool.get().await?;
                runs::get(&**conn, project_id, id).await?
            };
            if now.status == "ended" {
                return Ok(now);
            }
            if SystemTime::now() >= deadline {
                return Err(Error::Invalid(format!(
                    "run {} did not end within its time limit",
                    now.id
                )));
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    }

    /// Stops the runs of a shift the scheduler dropped: those it asked for,
    /// or those it admitted.
    async fn stop_shift(&self, shift: &Work) -> Result<(), Error> {
        let admitted: Vec<String> = reasons(shift).into_iter().filter_map(|r| r.admit).collect();
        let mut conn = self.pool.get().await?;
        let rows = conn
            .query(
                "SELECT id::text, project_id::text FROM agent_runtime.runs
                 WHERE status <> 'ended' AND (EXISTS (
                     SELECT 1 FROM unnest(labels) l WHERE l = $1 OR l LIKE $1 || '.%')
                   OR id::text = ANY($2))",
                &[&shift_label(&shift.key), &admitted],
            )
            .await?;
        for r in rows {
            let (id, project): (String, String) = (r.get(0), r.get(1));
            let tx = conn.transaction().await?;
            runs::end(
                &tx,
                &actor(),
                &project,
                &id,
                runs::outcome::CANCELLED,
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
    let http = Outbound::new("").map_err(Error::Invalid)?;
    start_with(database_url, pool, None, Places::default(), http, shutdown).await
}

/// [`start`], with the rooms where a room run's answer is said (RFC 0021),
/// how many runs may run at once, and the way to the shift hook.
pub async fn start_with(
    database_url: &str,
    pool: Pool,
    post: Option<agent_post::store::Store>,
    places: Places,
    http: Outbound,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<Runtime, Error> {
    let worker = ServerWorker {
        gate: Gatekeeper {
            pool: pool.clone(),
            post: post.clone(),
        },
        starter: Starter {
            pool: pool.clone(),
            http,
            post,
        },
    };
    let timing = timing();
    let mut settings = crate::scheduler::Settings::new(places, timing.merge);
    settings.poll = timing.poll;
    AgentShift::start(database_url, pool, Arc::new(worker), settings, shutdown).await
}

/// Ends as blocked the runs asked for directly that a refused shift was to
/// admit.
async fn refuse_admitted(pool: &Pool, shift: &Work, reason: &str) -> Result<(), Error> {
    let ids: Vec<String> = reasons(shift).into_iter().filter_map(|r| r.admit).collect();
    if ids.is_empty() {
        return Ok(());
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    for id in &ids {
        if let Some(row) = tx
            .query_opt(
                "SELECT project_id::text FROM agent_runtime.runs WHERE id::text = $1 AND status = 'queued'",
                &[id],
            )
            .await?
        {
            let project: String = row.get(0);
            runs::end(&tx, &actor(), &project, id, runs::outcome::BLOCKED, reason).await?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// The most shifts or wakes one request lists.
pub const MAX_LIST: i64 = 100;

/// The ids of a project's agents. agent-shift's tables hold every
/// project's, so what is listed is narrowed to these.
async fn agent_ids<C: GenericClient>(
    c: &C,
    project_id: &str,
    only: Option<&str>,
) -> Result<Vec<String>, Error> {
    if let Some(id) = only {
        // Refuses an id that is not one of the project's agents.
        agents::get(c, project_id, id).await?;
        return Ok(vec![id.to_string()]);
    }
    Ok(c.query(
        "SELECT id::text FROM agent_runtime.members
         WHERE project_id::text = $1 AND kind = 'agent' AND deleted_at IS NULL ORDER BY id",
        &[&project_id],
    )
    .await?
    .iter()
    .map(|r| r.get(0))
    .collect())
}

fn when(t: std::time::SystemTime) -> String {
    gojson::time(&chrono::DateTime::<Utc>::from(t))
}

/// A wake as the API shows it: what it carried, as the server read it,
/// and the shift that answered it, if one has.
fn wake_json(agent_id: &str, w: &AskRecord) -> Value {
    let reason = reason_of(&w.reason);
    json!({
        "id": w.id,
        "agent_id": agent_id,
        "source": w.source,
        "key": w.key,
        "task": reason.task,
        "labels": reason.labels,
        "prepare": reason.prepare,
        "escalation_id": reason.escalation_id,
        "data": reason.data,
        "created_at": when(w.created_at),
        "shift": w.work,
    })
}

/// Asks the gate again now for every one of a project's agents with wakes
/// waiting, as after its wake settings change: a shift put off outside the
/// old hours would otherwise wait for their next opening, not the new
/// hours'. Returns how many agents are due again.
pub async fn recheck<C: GenericClient>(
    runtime: &Runtime,
    c: &C,
    project_id: &str,
) -> Result<u64, Error> {
    let agents = agent_ids(c, project_id, None).await?;
    runtime.recheck(&agents).await
}

/// A project's latest shifts, newest first: one agent's, or every agent's.
/// A shift says how it ended, or why the gate refused or put it off, and
/// the wakes it answered (a deferred shift's wakes moved to the next).
pub async fn shifts<C: GenericClient>(
    c: &C,
    runtime: &Runtime,
    project_id: &str,
    agent_id: Option<&str>,
    limit: i64,
) -> Result<Vec<Value>, Error> {
    let limit = limit.clamp(1, MAX_LIST);
    let mut all: Vec<WorkRecord> = Vec::new();
    for id in agent_ids(c, project_id, agent_id).await? {
        // A shift that only admitted runs asked for directly is not a wake
        // of the agent's (RFC 0035): those runs are listed as runs. Read
        // further back, so they do not crowd out the agent's own shifts.
        let read = (limit * ADMITTED_READ).min(MAX_LIST * ADMITTED_READ);
        all.extend(
            runtime
                .work(&id, read)
                .await?
                .into_iter()
                .filter(|s| !only_admits(s)),
        );
    }
    all.sort_by_key(|s| std::cmp::Reverse(s.started_at));
    all.truncate(limit as usize);
    for s in &mut all {
        for w in &mut s.asks {
            readable(c, &s.agent, w).await?;
        }
    }
    Ok(all
        .iter()
        .map(|s| {
            json!({
                "key": s.key,
                "agent_id": s.agent,
                "status": s.status,
                "attempt": s.attempt,
                "gate": s.gate,
                "gate_reason": s.gate_reason,
                "outcome": s.outcome,
                "wait_key": s.wait_key,
                "started_at": when(s.started_at),
                "ended_at": s.ended_at.map(when),
                "wakes": s.asks.iter().map(|w| wake_json(&s.agent, w)).collect::<Vec<_>>(),
            })
        })
        .collect())
}

/// A project's latest wakes, newest first, answered or not. The wakes
/// admitting runs asked for directly (RFC 0035) are not the agent's, and
/// are left out.
pub async fn wakes<C: GenericClient>(
    c: &C,
    runtime: &Runtime,
    project_id: &str,
    agent_id: Option<&str>,
    limit: i64,
) -> Result<Vec<Value>, Error> {
    let limit = limit.clamp(1, MAX_LIST);
    let mut all: Vec<(String, AskRecord)> = Vec::new();
    for id in agent_ids(c, project_id, agent_id).await? {
        for w in runtime.asks(&id, ADMIT_SOURCE, limit).await? {
            all.push((id.clone(), w));
        }
    }
    // Wake ids rise with time across agents.
    all.sort_by_key(|(_, w)| std::cmp::Reverse(w.id));
    all.truncate(limit as usize);
    for (agent, w) in &mut all {
        readable(c, agent, w).await?;
    }
    Ok(all.iter().map(|(id, w)| wake_json(id, w)).collect())
}

/// A wait's signal or timeout, as listed: what the wait asks the agent to
/// do, not the scheduler's own record of it (RFC 0038).
async fn readable<C: GenericClient>(c: &C, agent: &str, w: &mut AskRecord) -> Result<(), Error> {
    if let Some((_, _, reason)) = waits::reason_for(c, agent, &w.source, &w.reason).await? {
        w.reason = serde_json::to_value(&reason).map_err(|e| Error::Invalid(e.to_string()))?;
    }
    Ok(())
}

/// A wake's reason, for code that reads agent-shift's records.
pub fn reason_of(value: &Value) -> Reason {
    serde_json::from_value(value.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {

    #[test]
    fn only_wakes_that_all_carry_on_direct_work_are_not_woken_work() {
        let direct = Reason {
            direct: true,
            ..Reason::default()
        };
        let woken = Reason::default();
        assert!(!woken_work(std::slice::from_ref(&direct)));
        assert!(woken_work(&[direct, woken.clone()]));
        assert!(woken_work(&[woken]));
        assert!(woken_work(&[]));
    }

    use super::*;

    fn shift(tasks: &[(&str, &[&str])]) -> Work {
        Work {
            key: "4b1c".into(),
            agent: "a1".into(),
            lane: String::new(),
            attempt: 1,
            asks: tasks
                .iter()
                .map(|(task, labels)| Received {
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

    /// A wake with this `goal` in its data, as `runs::go_on` sends it.
    fn going_on(goal: Option<&str>) -> Reason {
        Reason {
            task: "A person has decided the call you proposed.".into(),
            data: goal.map_or(Value::Null, |g| json!({ "goal": g })),
            ..Reason::default()
        }
    }

    #[test]
    fn a_goal_carries_on_only_when_every_wake_shares_it() {
        let fix = going_on(Some("Fix issue #1."));
        assert_eq!(
            goal_of(std::slice::from_ref(&fix)).as_deref(),
            Some("Fix issue #1.")
        );
        assert_eq!(
            goal_of(&[fix.clone(), fix.clone()]).as_deref(),
            Some("Fix issue #1.")
        );
        // Work begun elsewhere, or a different piece of work, leaves it
        // unset, so the run's own task is its goal.
        assert_eq!(goal_of(&[going_on(None)]), None);
        assert_eq!(goal_of(&[fix.clone(), going_on(Some("Answer Ben."))]), None);
        assert_eq!(goal_of(&[fix, going_on(None)]), None);
        assert_eq!(goal_of(&[]), None);
    }
}
