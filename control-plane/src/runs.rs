//! Runs and holds (RFC 0001, Holds and Runs). A run is one task given to
//! one agent. It is recorded when it is asked for; pre-flight checks every
//! hold, in a fixed order, and the first that holds is the run's reason
//! for not starting, a sentence a person can read. A run that passes waits
//! as `queued` for its session, which a worker starts; this module never
//! talks to agent-workspace.
//!
//! A hold is data: the kill switch (`stop_all`), an update draining the
//! project (`draining`), or one group paused (`paused`, its subgroups with
//! it). Setting the kill switch also ends every run not yet ended, in the
//! same transaction. A member paused or retired, and a budget spent
//! (`budgets`), hold its runs too.
//!
//! A run carries labels the application gives it, such as the work it is
//! for (`story:42`) or where it came from (`origin:chat`): budgets count
//! them, and runs are listed by them.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;

/// How an ended run ended, in the words job queues and CI systems use
/// (RFC 0065). A module of constants, so a misspelt outcome fails to
/// compile in place of being written to the database.
pub mod outcome {
    /// The agent finished.
    pub const DONE: &str = "done";
    /// It failed: its session could not start, or ended with an error.
    pub const FAILED: &str = "failed";
    /// Someone stopped it, or the kill switch did.
    pub const CANCELLED: &str = "cancelled";
    /// Pre-flight kept it from starting: a hold, a budget, the agent's
    /// status or its limits.
    pub const BLOCKED: &str = "blocked";
    /// A guardrail rule stopped it.
    pub const GUARDRAIL: &str = "guardrail";
    /// It spent its budget.
    pub const BUDGET_EXCEEDED: &str = "budget_exceeded";
    /// Its session was lost: agent-workspace or its sandbox host no longer
    /// knows it.
    pub const INTERRUPTED: &str = "interrupted";
    /// It reached its time limit.
    pub const TIMED_OUT: &str = "timed_out";
    /// Every outcome, as the database's check lists them.
    pub const ALL: &[&str] = &[
        DONE,
        FAILED,
        CANCELLED,
        BLOCKED,
        GUARDRAIL,
        BUDGET_EXCEEDED,
        INTERRUPTED,
        TIMED_OUT,
    ];
}
use crate::agents::{self, Agent};
use crate::audit::{Actor, record};
use crate::budgets;
use crate::ledger;
use crate::org;

/// Runs an agent may start in a UTC day when neither its settings nor the
/// project say otherwise.
pub const DEFAULT_RUNS_PER_DAY: i32 = 20;

/// A hold in force, or once in force.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Hold {
    pub id: String,
    pub kind: String,
    pub group_id: Option<String>,
    pub reason: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub set_at: DateTime<Utc>,
    pub set_by: Actor,
}

/// What a caller asks to hold.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct NewHold {
    /// `stop_all`, `draining` or `paused`.
    pub kind: String,
    /// The group, for `paused`.
    #[serde(default)]
    pub group_id: Option<String>,
    #[serde(default)]
    pub reason: String,
}

/// A run.
#[derive(Clone, Debug, Default, Serialize, PartialEq)]
pub struct Run {
    pub id: String,
    pub agent_id: String,
    pub revision: Option<i32>,
    pub task: String,
    /// `queued`, `running` or `ended`.
    pub status: String,
    /// When ended, one of [`outcome`]'s: `done`, `failed`, `cancelled`,
    /// `blocked`, `guardrail`, `budget_exceeded`, `interrupted` or
    /// `timed_out`.
    pub outcome: Option<String>,
    /// Why it was blocked or cancelled, in words.
    pub reason: String,
    pub budget_usd: f64,
    pub model: Option<String>,
    pub profile_id: Option<String>,
    pub harness: Option<String>,
    pub session_id: Option<String>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub ended_at: Option<DateTime<Utc>>,
    pub project_id: String,
    /// The last session event copied.
    pub last_seq: i64,
    /// The agent's final reply: its own account, not evidence.
    pub answer: String,
    /// What the run has cost so far: the sum of its ledger entries.
    pub cost_usd: f64,
    /// The labels the application gave it.
    pub labels: Vec<String>,
    /// The piece of the agent's work it belongs to, such as `chat:42`
    /// (RFC 0035): runs on one lane run one at a time. `None` for a run a
    /// shift asked for, or one from before lanes.
    #[serde(default)]
    pub lane: Option<String>,
    /// Whether its lane's shift has let it start (RFC 0035): a queued run
    /// not admitted is waiting for its lane or a limit.
    #[serde(skip)]
    pub admitted: bool,
    /// Why a queued run has not started, when it waits: `lane` while the
    /// run before it on its lane is still going, or the limit that is
    /// full, such as `agent:<id> 3 of 3` (RFC 0036). Filled in from the
    /// scheduler by [`crate::wakes::waiting`]; none otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_for: Option<String>,
    /// Its own time limit in minutes, when it was asked for with one
    /// (RFC 0039); `None` when its agent's applies.
    pub run_minutes: Option<i64>,
    /// The run that started it, when it is a child (RFC 0041).
    pub parent_run_id: Option<String>,
    /// What it and every run below it have cost so far (RFC 0041): its
    /// own `cost_usd` when it started none.
    pub tree_cost_usd: f64,
    /// The tools it was given, fewer than its agent's (RFC 0043); `None`
    /// when its agent's apply.
    pub tools: Option<Vec<String>>,
    /// The skills it was given, fewer than its agent's (RFC 0043); `None`
    /// when its agent's apply.
    pub skills: Option<Vec<String>>,
    /// The sandbox host its session is on, one of its profile's (RFC 0062);
    /// `None` until its session starts, or for a run from before.
    #[serde(default)]
    pub host: Option<String>,
    /// Whether its parent's agent started it with `subagent_run`
    /// (RFC 0067): a subagent starts no subagents of its own.
    #[serde(default)]
    pub subagent: bool,
    /// The run whose sandbox it took, kept warm for it (RFC 0069); `None`
    /// when it started in a sandbox of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warm_from: Option<String>,
    /// Its turn in its session when the session may serve several, the
    /// first being 1 (RFC 0069); `None` for a session of its own alone.
    #[serde(skip)]
    pub session_turn: Option<i32>,
}

const RUN_COLUMNS: &str = "id::text, member_id::text, revision, task, status, outcome, reason,
     budget_usd, model, profile_id::text, harness, session_id, created_at, started_at, ended_at,
     project_id::text, last_seq, answer,
     (SELECT coalesce(sum(l.cost_usd), 0)::float8 FROM agent_runtime.ledger_entries l
      WHERE l.run_id = agent_runtime.runs.id), labels, lane, admitted, run_minutes,
     parent_run_id::text,
     (WITH RECURSIVE tree(id) AS (
          SELECT agent_runtime.runs.id
          UNION ALL
          SELECT c.id FROM agent_runtime.runs c JOIN tree t ON c.parent_run_id = t.id)
      SELECT coalesce(sum(l.cost_usd), 0)::float8 FROM agent_runtime.ledger_entries l
      WHERE l.run_id IN (SELECT id FROM tree)),
     own_tools, own_skills, host, subagent, warm_from::text, session_turn";

fn scan_run(r: &tokio_postgres::Row) -> Run {
    Run {
        id: r.get(0),
        agent_id: r.get(1),
        revision: r.get(2),
        task: r.get(3),
        status: r.get(4),
        outcome: r.get(5),
        reason: r.get(6),
        budget_usd: r.get(7),
        model: r.get(8),
        profile_id: r.get(9),
        harness: r.get(10),
        session_id: r.get(11),
        created_at: r.get(12),
        started_at: r.get(13),
        ended_at: r.get(14),
        project_id: r.get(15),
        last_seq: r.get(16),
        answer: r.get(17),
        cost_usd: r.get(18),
        labels: r.get(19),
        lane: r.get(20),
        admitted: r.get(21),
        waiting_for: None,
        run_minutes: r.get::<_, Option<i32>>(22).map(i64::from),
        parent_run_id: r.get(23),
        tree_cost_usd: r.get(24),
        tools: r.get(25),
        skills: r.get(26),
        host: r.get(27),
        subagent: r.get(28),
        warm_from: r.get(29),
        session_turn: r.get(30),
    }
}

const HOLD_COLUMNS: &str = "id::text, kind, group_id::text, reason, set_at, set_by_kind, set_by_id";

fn scan_hold(r: &tokio_postgres::Row) -> Hold {
    Hold {
        id: r.get(0),
        kind: r.get(1),
        group_id: r.get(2),
        reason: r.get(3),
        set_at: r.get(4),
        set_by: Actor {
            kind: r.get(5),
            id: r.get(6),
        },
    }
}

/// The holds in force in a project, oldest first.
pub async fn holds<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Hold>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {HOLD_COLUMNS} FROM agent_runtime.holds
                 WHERE project_id = $1::text::uuid AND cleared_at IS NULL ORDER BY set_at, id"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan_hold).collect())
}

/// Sets a hold, recorded as `hold.set`. The kill switch also stops every
/// run not yet ended, each recorded as `run.cancelled`.
pub async fn set_hold(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    h: NewHold,
) -> Result<Hold, Error> {
    match (h.kind.as_str(), &h.group_id) {
        ("paused", Some(g)) => {
            let known = org::groups(tx, project_id)
                .await?
                .iter()
                .any(|x| &x.id == g);
            if !known {
                return Err(Error::NotFound("group".into()));
            }
        }
        ("paused", None) => return Err(Error::Invalid("pausing needs the group to pause".into())),
        ("stop_all" | "draining", None) => {}
        ("stop_all" | "draining", Some(_)) => {
            return Err(Error::Invalid(format!(
                "{} holds the whole project, not a group",
                h.kind
            )));
        }
        _ => {
            return Err(Error::Invalid(
                "a hold is stop_all, draining or paused".into(),
            ));
        }
    }
    lock(tx, project_id).await?;
    let row = tx
        .query_one(
            &format!(
                "INSERT INTO agent_runtime.holds (project_id, kind, group_id, reason, set_by_kind, set_by_id)
                 VALUES ($1::text::uuid, $2, $3::text::uuid, $4, $5, $6) RETURNING {HOLD_COLUMNS}"
            ),
            &[&project_id, &h.kind, &h.group_id, &h.reason.trim(), &actor.kind, &actor.id],
        )
        .await?;
    let hold = scan_hold(&row);
    // The kill switch stops every run: their rows are locked before the
    // audit chain, as a run ending meanwhile takes its row and then the
    // chain's lock (see `lock_going_of_member`).
    if hold.kind == "stop_all" {
        tx.query(
            "SELECT id FROM agent_runtime.runs
             WHERE project_id = $1::text::uuid AND status <> 'ended' ORDER BY id FOR UPDATE",
            &[&project_id],
        )
        .await?;
    }
    record(
        tx,
        project_id,
        actor,
        "hold.set",
        "hold",
        &hold.id,
        serde_json::to_value(&h).unwrap_or_default(),
    )
    .await?;
    if hold.kind == "stop_all" {
        let going = tx
            .query(
                "SELECT id::text FROM agent_runtime.runs WHERE project_id = $1::text::uuid AND status <> 'ended'",
                &[&project_id],
            )
            .await?;
        for row in going {
            let id: String = row.get(0);
            end(
                tx,
                actor,
                project_id,
                &id,
                outcome::CANCELLED,
                "the kill switch was set",
            )
            .await?;
        }
        // Warm sandboxes too (RFC 0069): nothing an agent left runs on.
        crate::warm::end_all(tx, actor, project_id).await?;
        tell_everyone(
            tx,
            project_id,
            &hold.id,
            "Every agent is stopped",
            &stopped_body(&hold.reason),
        )
        .await?;
    }
    Ok(hold)
}

/// What the notice of the kill switch says: why, when a reason was given,
/// and what it means.
fn stopped_body(reason: &str) -> String {
    let what =
        "Runs that were going are stopped, and new runs are refused until someone resumes them.";
    if reason.is_empty() {
        what.to_string()
    } else {
        format!("{reason}\n\n{what}")
    }
}

/// The notice key of a kill switch: resuming clears its notices.
fn hold_notice_key(id: &str) -> String {
    format!("hold:{id}")
}

/// Tells every person of the project, urgently, that every agent was
/// stopped or resumed (RFC 0061): the server tells them, so a stop set with
/// a key is told as one set in the console is.
async fn tell_everyone(
    tx: &Transaction<'_>,
    project_id: &str,
    hold_id: &str,
    title: &str,
    body: &str,
) -> Result<(), Error> {
    let people = crate::notices::people_of(tx, project_id).await?;
    let notice = agent_herald::Notice::new("hold.stop_all", agent_herald::Severity::Urgent, title)
        .body(body)
        .key(&hold_notice_key(hold_id))
        .link("/");
    crate::notices::tell(tx, &people, &notice).await?;
    Ok(())
}

/// Clears a hold, recorded as `hold.cleared`.
pub async fn clear_hold(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
) -> Result<(), Error> {
    lock(tx, project_id).await?;
    let cleared = tx
        .query_opt(
            "UPDATE agent_runtime.holds SET cleared_at = now()
             WHERE project_id = $1::text::uuid AND id::text = $2 AND cleared_at IS NULL
             RETURNING kind",
            &[&project_id, &id],
        )
        .await?;
    let Some(row) = cleared else {
        return Err(Error::NotFound("hold in force".into()));
    };
    let kind: String = row.get(0);
    if kind == "stop_all" {
        // The stop's notices are over; everyone is told agents run again.
        crate::notices::acknowledge(tx, &hold_notice_key(id)).await?;
        tell_everyone(
            tx,
            project_id,
            &format!("{id}:resumed"),
            "Every agent is resumed",
            "Agents start runs again. Runs stopped by the kill switch are not started again.",
        )
        .await?;
    }
    record(
        tx,
        project_id,
        actor,
        "hold.cleared",
        "hold",
        id,
        serde_json::json!({}),
    )
    .await
}

/// Takes the project's runs lock: a hold set and a run started never pass
/// each other.
async fn lock(tx: &Transaction<'_>, project_id: &str) -> Result<(), Error> {
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('runs:' || $1::text))",
        &[&project_id],
    )
    .await?;
    Ok(())
}

/// Every hold on a run of `agent`, in a fixed order; the first is the
/// answer. `Ok(None)`: nothing holds it.
pub async fn preflight<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent: &Agent,
    labels: &[String],
    now: DateTime<Utc>,
) -> Result<Option<String>, Error> {
    let name = &agent.member.place.name;
    match agent.member.status.as_str() {
        "paused" => {
            return Ok(Some(format!(
                "{name} is paused: it starts no run until it is resumed"
            )));
        }
        "retired" => return Ok(Some(format!("{name} is retired"))),
        _ => {}
    }
    let in_force = holds(c, project_id).await?;
    if in_force.iter().any(|h| h.kind == "stop_all") {
        return Ok(Some(
            "the kill switch is on: no run starts until it is cleared".into(),
        ));
    }
    if in_force.iter().any(|h| h.kind == "draining") {
        return Ok(Some(
            "the project is updating: runs start again when it ends".into(),
        ));
    }
    if let Some(group) = &agent.member.place.group_id {
        let groups = org::groups(c, project_id).await?;
        // The agent's group and every group above it.
        let mut at = Some(group.clone());
        while let Some(g) = at {
            if in_force
                .iter()
                .any(|h| h.kind == "paused" && h.group_id.as_deref() == Some(&g))
            {
                let gname = groups
                    .iter()
                    .find(|x| x.id == g)
                    .map(|x| x.input.name.clone())
                    .unwrap_or_default();
                return Ok(Some(format!(
                    "{gname} is paused: {name} starts no run until it is resumed"
                )));
            }
            at = groups
                .iter()
                .find(|x| x.id == g)
                .and_then(|x| x.input.parent_id.clone());
        }
    }
    let limit = if agent.settings.runs_per_day > 0 {
        agent.settings.runs_per_day
    } else {
        DEFAULT_RUNS_PER_DAY
    };
    let started: i64 = c
        .query_one(
            "SELECT count(*) FROM agent_runtime.runs
             WHERE member_id::text = $1 AND created_at >= $2 AND outcome IS DISTINCT FROM $3::text",
            &[
                &agent.member.id,
                &ledger::start_of_day(now),
                &outcome::BLOCKED,
            ],
        )
        .await?
        .get(0);
    if started >= limit as i64 {
        return Ok(Some(format!(
            "{name} has started its {limit} runs for today"
        )));
    }
    let spent = ledger::spent_today(c, &agent.member.id, now).await?;
    if spent >= agent.settings.daily_budget_usd {
        return Ok(Some(format!(
            "{name} has spent its ${} for today",
            agent.settings.daily_budget_usd
        )));
    }
    for b in budgets::covering(c, project_id, &agent.member, labels, now).await? {
        if b.spent_usd >= b.limit_usd {
            let who = budgets::describe(c, project_id, &b).await?;
            return Ok(Some(format!(
                "{who} has spent its ${} for this {}",
                b.limit_usd, b.period
            )));
        }
    }
    // The settings again, as the grade and project are now: a grade
    // lowered since the settings were saved holds the run.
    let mut current = agent.settings.clone();
    if let Err(e) = agents::check_settings(c, project_id, &agent.member, &mut current).await {
        let why = e.to_string();
        let why = why.strip_prefix("invalid: ").unwrap_or(&why);
        return Ok(Some(format!(
            "{name}'s settings are no longer allowed: {why}"
        )));
    }
    Ok(None)
}

/// What a caller may narrow for one run: a compute tier in place of the
/// agent's own model, within its grade's highest, and the most the run may
/// spend, below what its agent's day and its budgets leave.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(default)]
    pub tier: Option<i16>,
    #[serde(default)]
    pub budget_usd: Option<f64>,
    /// How long the run may go, in minutes, in place of its agent's own
    /// time limit (RFC 0039).
    #[serde(default)]
    pub run_minutes: Option<i64>,
    /// The tools it may call, of its agent's, in place of all of them
    /// (RFC 0043).
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// The skills it is given, of its agent's, in place of all of them
    /// (RFC 0043).
    #[serde(default)]
    pub skills: Option<Vec<String>>,
    /// Its own model, served by its own profile, in place of its agent's
    /// or a tier's (RFC 0048).
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub profile_id: Option<String>,
}

/// Checks that a run's own tools and skills are its agent's (RFC 0043): a
/// run is given fewer than its agent has, never another.
fn check_own(agent: &Agent, limits: &Limits) -> Result<(), Error> {
    let name = &agent.member.place.name;
    if let Some(tools) = &limits.tools {
        let has = agent.settings.tools.as_deref().unwrap_or_default();
        // `show` is the server's own tool, not in the agent's list: its
        // agent has it when `canvas` is on (RFC 0074).
        let shows = |t: &String| t == crate::canvas::TOOL && agent.settings.canvas.is_some();
        if let Some(t) = tools.iter().find(|t| !has.contains(t) && !shows(t)) {
            return Err(Error::Invalid(format!(
                "{t} is not one of {name}'s tools: a run is given only tools its agent has"
            )));
        }
    }
    if let Some(skills) = &limits.skills
        && let Some(s) = skills.iter().find(|s| !agent.settings.skills.contains(s))
    {
        return Err(Error::Invalid(format!(
            "{s} is not one of {name}'s skills: a run is given only skills its agent has"
        )));
    }
    Ok(())
}

/// Checks `limits` against the agent's grade and the project's tiers.
async fn check_limits<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent: &Agent,
    limits: &Limits,
) -> Result<(), Error> {
    if let Some(b) = limits.budget_usd
        && !(b.is_finite() && b > 0.0)
    {
        return Err(Error::Invalid("a run's budget is more than $0".into()));
    }
    if let Some(m) = limits.run_minutes
        && !(1..=240).contains(&m)
    {
        return Err(Error::Invalid(
            "a run's time limit is 1 to 240 minutes".into(),
        ));
    }
    let Some(t) = limits.tier else {
        return Ok(());
    };
    if !(0..=crate::tiers::MAX_TIER).contains(&t) {
        return Err(Error::Invalid(format!(
            "a tier is T0 to T{}",
            crate::tiers::MAX_TIER
        )));
    }
    if let Some(grade) = &agent.member.place.grade_id {
        let grade = org::grade(c, project_id, grade).await?;
        if let Some(max) = grade.input.max_tier
            && t > max
        {
            return Err(Error::Invalid(format!(
                "{} is a {}, who may use compute up to T{max}",
                agent.member.place.name, grade.input.name
            )));
        }
    }
    let known = c
        .query_opt(
            "SELECT 1 FROM agent_runtime.compute_tiers WHERE company_id = $1::text::uuid AND tier = $2",
            &[&project_id, &t],
        )
        .await?
        .is_some();
    if !known {
        return Err(Error::Invalid(format!("the project has no model for T{t}")));
    }
    Ok(())
}

/// Asks for a run: records it, checks every hold, and leaves it `queued`
/// for its session, or ends it as `blocked` with the reason. Recorded as
/// `run.requested`, and `run.blocked` when held. `inputs` are uploads
/// the run is given (RFC 0022); a blocked run is given none, so they can
/// be given to the next. A run asked for with `parent_run_id` is that
/// run's child (RFC 0041): it carries its parent's labels before its own.
#[allow(clippy::too_many_arguments)]
pub async fn request(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    agent_id: &str,
    task: &str,
    labels: &[String],
    limits: &Limits,
    inputs: &[String],
    parent_run_id: Option<&str>,
) -> Result<Run, Error> {
    let parent = parent_run_id.map(|p| (p, false));
    request_run(
        tx, actor, project_id, agent_id, task, labels, limits, inputs, parent,
    )
    .await
}

/// Asks for a subagent (RFC 0067): a child of `parent`, of `agent`, its
/// own agent or one of its helpers (RFC 0068), started by its
/// `subagent_run`. It is marked `subagent` and `awaited`, as the call that
/// asked for it holds for its answer from the start; otherwise it is asked
/// for as [`request`] asks for a child.
pub async fn request_subagent(
    tx: &Transaction<'_>,
    actor: &Actor,
    parent: &Run,
    agent: &str,
    task: &str,
    limits: &Limits,
) -> Result<Run, Error> {
    let project = &parent.project_id;
    let parent = Some((parent.id.as_str(), true));
    request_run(tx, actor, project, agent, task, &[], limits, &[], parent).await
}

/// [`request`], with the parent and whether the run is its subagent.
#[allow(clippy::too_many_arguments)]
async fn request_run(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    agent_id: &str,
    task: &str,
    labels: &[String],
    limits: &Limits,
    inputs: &[String],
    parent: Option<(&str, bool)>,
) -> Result<Run, Error> {
    let parent_run_id = parent.map(|(p, _)| p);
    let subagent = parent.is_some_and(|(_, s)| s);
    let task = task.trim();
    if task.is_empty() || task.chars().count() > 20_000 {
        return Err(Error::Invalid("a task is 1 to 20,000 characters".into()));
    }
    if labels.len() > 10 || !labels.iter().all(|l| budgets::label_ok(l)) {
        return Err(Error::Invalid(LABEL_RULE.into()));
    }
    lock(tx, project_id).await?;
    let labels = match parent_run_id {
        Some(parent) => child_labels(&check_parent(tx, project_id, parent).await?.labels, labels)?,
        None => labels.to_vec(),
    };
    let labels = labels.as_slice();
    let agent = agents::get(tx, project_id, agent_id).await?;
    check_limits(tx, project_id, &agent, limits).await?;
    check_own(&agent, limits)?;
    let now = Utc::now();
    // Checked before the run is written, so it does not count against
    // its own day.
    let held = preflight(tx, project_id, &agent, labels, now).await?;
    let mut budget = run_budget(tx, project_id, &agent, labels, now).await?;
    if let Some(cap) = limits.budget_usd {
        budget = budget.min(cap);
    }
    let (model, profile_id, harness) = match own_model(tx, project_id, limits).await? {
        Some((model, profile)) => (Some(model), Some(profile), agent.settings.harness.clone()),
        None => model_of(tx, project_id, &agent, limits.tier).await?,
    };
    let row = tx
        .query_one(
            &format!(
                "INSERT INTO agent_runtime.runs (project_id, member_id, revision, task, status, budget_usd,
                     model, profile_id, harness, created_by_kind, created_by_id, labels, run_minutes,
                     parent_run_id, own_tools, own_skills, subagent, awaited)
                 VALUES ($1::text::uuid, $2::text::uuid, $3, $4, 'queued', $5, $6, $7::text::uuid, $8, $9, $10, $11, $12,
                     $13::text::uuid, $14, $15, $16, $16)
                 RETURNING {RUN_COLUMNS}"
            ),
            &[
                &project_id,
                &agent_id,
                &agent.revision,
                &task,
                &budget,
                &model,
                &profile_id,
                &harness,
                &actor.kind,
                &actor.id,
                &labels,
                &limits.run_minutes.map(|m| m as i32),
                &parent_run_id,
                &limits.tools,
                &limits.skills,
                &subagent,
            ],
        )
        .await?;
    let run = scan_run(&row);
    record(tx, project_id, actor, "run.requested", "run", &run.id, {
        let mut data = serde_json::json!({
            "agent_id": agent_id, "revision": agent.revision, "labels": labels,
            "tier": limits.tier, "budget_usd": limits.budget_usd,
        });
        // Only when asked for, so a run without one records what it
        // always did.
        if let Some(m) = limits.run_minutes {
            data["run_minutes"] = serde_json::json!(m);
        }
        if let Some(p) = parent_run_id {
            data["parent_run_id"] = serde_json::json!(p);
        }
        if let Some(t) = &limits.tools {
            data["tools"] = serde_json::json!(t);
        }
        if let Some(s) = &limits.skills {
            data["skills"] = serde_json::json!(s);
        }
        if subagent {
            data["subagent"] = serde_json::json!(true);
        }
        data
    })
    .await?;
    match held {
        None => {
            crate::uploads::give(tx, actor, project_id, agent_id, &run.id, inputs).await?;
            Ok(run)
        }
        Some(why) => end(tx, actor, project_id, &run.id, outcome::BLOCKED, &why).await,
    }
}

const LABEL_RULE: &str =
    "a run has at most 10 labels, each 1 to 100 lower-case letters, digits, :, _, . and -";

/// How many runs deep a tree of runs may go (RFC 0041): a run, its child
/// and its child's child; a fourth is refused.
pub const MAX_DEPTH: i64 = 3;

/// The parent a child is asked for under: a run of the project that has
/// not ended, and not already [`MAX_DEPTH`] deep.
async fn check_parent<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Result<Run, Error> {
    let parent = match get(c, project_id, id).await {
        Err(Error::NotFound(_)) => {
            return Err(Error::Invalid(format!(
                "the parent run {id} is not one of this project's"
            )));
        }
        other => other?,
    };
    // A parent that ended may still be given children (RFC 0046): an
    // application carries its work on, one step after another, without
    // waking the parent's agent between them. A stopped parent may not:
    // stopping a run ends its whole tree.
    if parent.outcome.as_deref() == Some(outcome::CANCELLED) {
        return Err(Error::Invalid(format!(
            "the parent run {id} was stopped: a stopped run starts no children"
        )));
    }
    let depth: i64 = c
        .query_one(
            "WITH RECURSIVE up(id, parent) AS (
                 SELECT id, parent_run_id FROM agent_runtime.runs WHERE id::text = $1
                 UNION ALL
                 SELECT r.id, r.parent_run_id FROM agent_runtime.runs r JOIN up ON r.id = up.parent)
             SELECT count(*) FROM up",
            &[&id],
        )
        .await?
        .get(0);
    if depth >= MAX_DEPTH {
        return Err(Error::Invalid(format!(
            "runs go at most {MAX_DEPTH} deep: the parent run {id} is already the last"
        )));
    }
    Ok(parent)
}

/// The labels a run is given and the application's own of its parent:
/// a chat's budget, say, counts what its runs' children spend. The labels
/// the server adds to a woken run (`woken`, `shift:...`) stay the
/// parent's, and so does its `thread:` label (RFC 0045): a child starts
/// with no conversation, not its agent's earlier runs of the parent's
/// thread. A child given a thread of its own keeps it.
fn child_labels(parent: &[String], own: &[String]) -> Result<Vec<String>, Error> {
    let mut labels: Vec<String> = parent
        .iter()
        .filter(|l| !is_servers_label(l) && !l.starts_with(crate::memory::THREAD_LABEL))
        .cloned()
        .collect();
    for l in own {
        if !labels.contains(l) {
            labels.push(l.clone());
        }
    }
    if labels.len() > 10 {
        return Err(Error::Invalid(format!(
            "a child carries its parent's labels: with its own that is {}, and {LABEL_RULE}",
            labels.len()
        )));
    }
    Ok(labels)
}

/// Whether the server gave a run this label when it was woken.
fn is_servers_label(label: &str) -> bool {
    label == crate::wake_settings::WOKEN || label.starts_with("shift:")
}

/// The most a run may spend: what is left of its agent's day and of every
/// budget it counts against, whichever is least. Never below nothing: a
/// run with nothing left is refused at pre-flight anyway.
async fn run_budget<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent: &Agent,
    labels: &[String],
    now: DateTime<Utc>,
) -> Result<f64, Error> {
    let spent_today = ledger::spent_today(c, &agent.member.id, now).await?;
    let mut left = agent.settings.daily_budget_usd - spent_today;
    for b in budgets::covering(c, project_id, &agent.member, labels, now).await? {
        left = left.min(b.limit_usd - b.spent_usd);
    }
    Ok(left.max(0.0))
}

/// A run's own model and profile (RFC 0048), both or neither, never beside
/// a tier, the profile one of the project's.
async fn own_model<C: GenericClient>(
    c: &C,
    project_id: &str,
    limits: &Limits,
) -> Result<Option<(String, String)>, Error> {
    let (model, profile) = match (&limits.model, &limits.profile_id) {
        (None, None) => return Ok(None),
        (Some(m), Some(p)) if !m.trim().is_empty() => (m.trim().to_string(), p.clone()),
        _ => {
            return Err(Error::Invalid(
                "a run's own model needs both model and profile_id".into(),
            ));
        }
    };
    if limits.tier.is_some() {
        return Err(Error::Invalid(
            "a run has its own model or a tier, not both".into(),
        ));
    }
    let known = c
        .query_opt(
            "SELECT 1 FROM agent_runtime.provider_profiles
             WHERE id::text = $1 AND company_id = $2::text::uuid",
            &[&profile, &project_id],
        )
        .await?;
    if known.is_none() {
        return Err(Error::Invalid(format!(
            "no profile {profile} in this project"
        )));
    }
    Ok(Some((model, profile)))
}

/// The model, profile and harness a run uses: the tier asked for, its
/// own tier's, or its own.
pub(crate) async fn model_of<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent: &Agent,
    tier: Option<i16>,
) -> Result<(Option<String>, Option<String>, String), Error> {
    let s = &agent.settings;
    match tier.or(s.tier) {
        Some(t) => {
            let row = c
                .query_opt(
                    "SELECT model, profile_id::text, harness FROM agent_runtime.compute_tiers
                     WHERE company_id = $1::text::uuid AND tier = $2",
                    &[&project_id, &t],
                )
                .await?;
            Ok(match row {
                Some(r) => (Some(r.get(0)), Some(r.get(1)), r.get(2)),
                None => (None, None, s.harness.clone()),
            })
        }
        None => Ok((s.model.clone(), s.profile_id.clone(), s.harness.clone())),
    }
}

/// Ends a run not yet ended with an outcome and its reason, recorded as
/// `run.<outcome>`, and writes its episode into its agent's memory. A run
/// already ended is left as it is.
///
/// A run stopped stops every run below it (RFC 0041). A child that ends
/// any other way than blocked or cancelled wakes its parent's agent, unless
/// the parent was cancelled; a child cancelled on its own wakes it from
/// [`stop`].
pub async fn end(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    outcome: &str,
    reason: &str,
) -> Result<Run, Error> {
    // A stop ends every run below this one too: their rows are locked
    // before this one's end writes to the audit chain.
    if outcome == outcome::CANCELLED {
        lock_below(tx, id).await?;
    }
    let (run, now) = finish(tx, actor, project_id, id, outcome, reason).await?;
    if now {
        if outcome == outcome::CANCELLED {
            stop_below(tx, actor, project_id, id).await?;
        } else {
            // Answers people gave to its questions while it went wake it
            // now (RFC 0074), a blocked run too: it is over for good.
            crate::canvases::wake_answers(tx, &run).await?;
            if outcome != outcome::BLOCKED {
                wake_parent(tx, &run).await?;
            }
        }
    }
    Ok(run)
}

/// Locks a member's runs not yet ended, with every run below them, in one
/// order, before the caller writes to the audit chain, and answers the
/// member's own. Ending a run takes its row and then the chain's lock; a
/// caller that took the chain's lock first and then ended these runs
/// would wait on a run's row while that run's own end waited on the
/// chain: a deadlock. Locking the rows first makes it wait for such an
/// end instead, and then finds that run ended.
pub async fn lock_going_of_member(
    tx: &Transaction<'_>,
    project_id: &str,
    member_id: &str,
) -> Result<Vec<String>, Error> {
    let rows = tx
        .query(
            "WITH RECURSIVE tree(id) AS (
                 SELECT id FROM agent_runtime.runs
                 WHERE project_id = $1::text::uuid AND member_id::text = $2 AND status <> 'ended'
                 UNION ALL
                 SELECT c.id FROM agent_runtime.runs c JOIN tree t ON c.parent_run_id = t.id)
             SELECT r.id::text, r.member_id::text = $2 FROM agent_runtime.runs r
             WHERE r.id IN (SELECT id FROM tree)
             ORDER BY r.id FOR UPDATE",
            &[&project_id, &member_id],
        )
        .await?;
    // A row ended while this waited for it is locked but left out.
    let ids: Vec<String> = rows
        .iter()
        .filter(|r| r.get::<_, bool>(1))
        .map(|r| r.get(0))
        .collect();
    let going = tx
        .query(
            "SELECT id::text FROM agent_runtime.runs
             WHERE id::text = ANY($1) AND status <> 'ended' ORDER BY created_at, id",
            &[&ids],
        )
        .await?;
    Ok(going.iter().map(|r| r.get(0)).collect())
}

/// Ends one run, and answers it with whether this call ended it.
async fn finish(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    outcome: &str,
    reason: &str,
) -> Result<(Run, bool), Error> {
    let row = tx
        .query_opt(
            &format!(
                "UPDATE agent_runtime.runs SET status = 'ended', outcome = $3, reason = $4, ended_at = now()
                 WHERE project_id = $1::text::uuid AND id::text = $2 AND status <> 'ended'
                 RETURNING {RUN_COLUMNS}"
            ),
            &[&project_id, &id, &outcome, &reason],
        )
        .await?;
    match row {
        Some(r) => {
            let run = scan_run(&r);
            record(
                tx,
                project_id,
                actor,
                &format!("run.{outcome}"),
                "run",
                id,
                serde_json::json!({ "reason": reason }),
            )
            .await?;
            // Errors in a row and breakers are stuck work; a run done ends
            // its agent's errors.
            crate::escalations::after_run_ended(tx, project_id, &run).await?;
            // What happened, kept in its agent's memory if and only if the
            // end is.
            crate::memory::episode(tx, &run).await?;
            // A conversation that outgrew its budget asks for its summary;
            // a summary run's answer becomes it (RFC 0014 step 2).
            crate::conversation::summary_ended(tx, &run).await?;
            crate::conversation::after_run_ended(tx, &run).await?;
            Ok((run, true))
        }
        None => Ok((get(tx, project_id, id).await?, false)),
    }
}

/// Stops one run and every run below it, leaving their agents as they
/// are. A run that has ended still stops its children: a parent often
/// ends while they go, and is woken when they end. A child stopped this
/// way, on its own, wakes its parent's agent to say so.
pub async fn stop(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
) -> Result<Run, Error> {
    get(tx, project_id, id).await?;
    let who = format!("stopped by {}:{}", actor.kind, actor.id);
    let (run, now) = finish(tx, actor, project_id, id, outcome::CANCELLED, &who).await?;
    stop_below(tx, actor, project_id, id).await?;
    if now {
        wake_parent(tx, &run).await?;
    }
    Ok(run)
}

/// Locks every run below `id` not yet ended, in one order.
async fn lock_below(tx: &Transaction<'_>, id: &str) -> Result<(), Error> {
    tx.query(
        "WITH RECURSIVE tree(id) AS (
             SELECT id FROM agent_runtime.runs WHERE parent_run_id::text = $1
             UNION ALL
             SELECT c.id FROM agent_runtime.runs c JOIN tree t ON c.parent_run_id = t.id)
         SELECT r.id FROM agent_runtime.runs r
         WHERE r.id IN (SELECT id FROM tree) AND r.status <> 'ended'
         ORDER BY r.id FOR UPDATE",
        &[&id],
    )
    .await?;
    Ok(())
}

/// Stops every run below `id` that has not ended, each recorded as
/// `run.cancelled`; none of them wakes its parent.
async fn stop_below(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
) -> Result<(), Error> {
    let below = tx
        .query(
            "WITH RECURSIVE tree(id) AS (
                 SELECT id FROM agent_runtime.runs WHERE parent_run_id::text = $1
                 UNION ALL
                 SELECT c.id FROM agent_runtime.runs c JOIN tree t ON c.parent_run_id = t.id)
             SELECT r.id::text FROM agent_runtime.runs r JOIN tree USING (id)
             WHERE r.status <> 'ended' ORDER BY r.created_at, r.id",
            &[&id],
        )
        .await?;
    let why = format!("its parent run {id} was stopped");
    for row in below {
        let child: String = row.get(0);
        finish(tx, actor, project_id, &child, outcome::CANCELLED, &why).await?;
    }
    Ok(())
}

/// The most of a child's answer its parent's wake carries.
const ANSWER_IN_WAKE: usize = 12_000;

/// Wakes the agent of a child's parent with how the child ended and its
/// answer, on the parent's lane, once per child (RFC 0041). The wake goes
/// on with the parent's work and is the same kind of work: when a person
/// or an application asked for the parent, the settings for woken work
/// (switch, hours, caps) do not hold it, as they never held the child;
/// when the parent was itself woken work, they do. Nothing when the run
/// has no parent or its parent was stopped.
async fn wake_parent(tx: &Transaction<'_>, child: &Run) -> Result<(), Error> {
    let Some(parent_id) = &child.parent_run_id else {
        return Ok(());
    };
    let parent = get(tx, &child.project_id, parent_id).await?;
    if parent.outcome.as_deref() == Some(outcome::CANCELLED) {
        return Ok(());
    }
    // A subagent whose `subagent_run` call still holds for it gives its
    // answer there (RFC 0067). Read here, after this run's end locked its
    // row: a call that gives up the wait clears `awaited` only while the
    // run has not ended, so the answer goes to the call or to this wake,
    // never both. A parent that ended has no call left to answer.
    let awaited: bool = tx
        .query_one(
            "SELECT awaited FROM agent_runtime.runs WHERE id::text = $1",
            &[&child.id],
        )
        .await?
        .get(0);
    if awaited && parent.status != "ended" {
        return Ok(());
    }
    let name = agents::get(tx, &child.project_id, &child.agent_id)
        .await?
        .member
        .place
        .name;
    let outcome = child.outcome.as_deref().unwrap_or("ended");
    let what = if child.answer.trim().is_empty() {
        format!("It gave no answer. Why it ended: {}", child.reason)
    } else {
        let answer: String = child.answer.chars().take(ANSWER_IN_WAKE).collect();
        let cut = if answer.len() < child.answer.len() {
            "\n\n(Its answer goes on; read the whole run.)"
        } else {
            ""
        };
        format!("Its answer:\n\n{answer}{cut}")
    };
    let task: String = child.task.chars().take(1_000).collect();
    let told = format!(
        "The run {} you started for {name} has ended: {outcome}.\n\nIts task: {task}\n\n{what}",
        child.id
    );
    let data = serde_json::json!({
        "parent_run_id": parent.id, "child_run_id": child.id, "outcome": outcome,
    });
    let key = format!("run:{}:ended", child.id);
    // Its answer may hold what it read from outside.
    let outside = crate::memory::tainted(tx, child).await?;
    go_on(tx, &parent, CHILD_SOURCE, key, told, data, outside).await
}

/// Wakes a run's agent to go on with that run's work, told `told`: on its
/// lane, with its labels, once per `key`, and the same kind of work as it
/// was (RFC 0044). `outside` says that `told` may hold outside content.
pub(crate) async fn go_on(
    tx: &Transaction<'_>,
    run: &Run,
    source: &str,
    key: String,
    told: String,
    mut data: serde_json::Value,
    outside: bool,
) -> Result<(), Error> {
    // A project with a shift hook decides what the woken run is (RFC
    // 0042): the wake prepares, and the application is given the task it
    // would have run, so its own limits hold the run as they hold every
    // other it starts.
    let prepare = crate::shift_hook::get(tx, &run.project_id).await?.is_some();
    // The task the work began with goes along, so each later wake can say
    // it again; a wake told of the run before would otherwise quote that
    // run's own wake, and the first task would be cut away.
    data["goal"] = serde_json::json!(goal_of(tx, run).await?);
    if prepare {
        data["task"] = serde_json::json!(told);
    }
    let wake = crate::wakes::NewWake {
        agent_id: run.agent_id.clone(),
        task: if prepare { String::new() } else { told },
        labels: run
            .labels
            .iter()
            .filter(|l| !is_servers_label(l))
            .cloned()
            .collect(),
        key: Some(key),
        prepare,
        data,
        present: true,
        lane: run.lane.clone(),
        direct: !run.labels.iter().any(|l| l == crate::wake_settings::WOKEN),
        outside,
        ..Default::default()
    };
    crate::wakes::wake(
        tx,
        &crate::wakes::actor(),
        &run.project_id,
        source,
        &wake,
        None,
    )
    .await?;
    Ok(())
}

/// The source of the wake a child's end sends its parent's agent.
pub const CHILD_SOURCE: &str = "child";

/// The task a run's work began with: the first task of the runs that went
/// on from one another after decisions and children's ends, or the run's
/// own task when it began the work.
pub async fn goal_of<C: GenericClient>(c: &C, run: &Run) -> Result<String, Error> {
    let row = c
        .query_opt(
            "SELECT goal FROM agent_runtime.runs WHERE id::text = $1",
            &[&run.id],
        )
        .await?;
    let goal: Option<String> = row.and_then(|r| r.get(0));
    Ok(goal.unwrap_or_else(|| run.task.clone()))
}

/// Keeps the task a woken run's work began with, set as the run is asked
/// for, before it starts.
pub(crate) async fn set_goal<C: GenericClient>(
    c: &C,
    run_id: &str,
    goal: &str,
) -> Result<(), Error> {
    c.execute(
        "UPDATE agent_runtime.runs SET goal = $2 WHERE id::text = $1",
        &[&run_id, &goal],
    )
    .await?;
    Ok(())
}

/// One run.
pub async fn get<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Result<Run, Error> {
    let row = c
        .query_opt(
            &format!("SELECT {RUN_COLUMNS} FROM agent_runtime.runs WHERE project_id = $1::text::uuid AND id::text = $2"),
            &[&project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound("run".into()))?;
    Ok(scan_run(&row))
}

/// The prompt a run's session was started with: its agent's instructions
/// at that moment, the memory pack and the task. `None` when the run never
/// started a session, or was imported.
pub async fn prompt<C: GenericClient>(
    c: &C,
    project_id: &str,
    id: &str,
) -> Result<Option<String>, Error> {
    let row = c
        .query_opt(
            "SELECT prompt FROM agent_runtime.runs
             WHERE project_id = $1::text::uuid AND id::text = $2",
            &[&project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound("run".into()))?;
    Ok(row.get(0))
}

/// A project's runs, newest first, for one agent and with one label when
/// given.
pub async fn list<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: Option<&str>,
    label: Option<&str>,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<Run>, Error> {
    select(c, project_id, agent_id, label, status, None, limit, false).await
}

/// A project's runs as they are shown to people and applications: newest
/// first, filtered as [`list`] is and, when given, to the children of one
/// run (RFC 0041). The runs of an agent deleted for good are left out: only
/// what they cost is kept (RFC 0076).
pub async fn list_where<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: Option<&str>,
    label: Option<&str>,
    status: Option<&str>,
    parent_run_id: Option<&str>,
    limit: i64,
) -> Result<Vec<Run>, Error> {
    select(
        c,
        project_id,
        agent_id,
        label,
        status,
        parent_run_id,
        limit,
        true,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn select<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: Option<&str>,
    label: Option<&str>,
    status: Option<&str>,
    parent_run_id: Option<&str>,
    limit: i64,
    shown: bool,
) -> Result<Vec<Run>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {RUN_COLUMNS} FROM agent_runtime.runs
                 WHERE project_id = $1::text::uuid AND ($2::text IS NULL OR member_id::text = $2)
                   AND ($3::text IS NULL OR $3 = ANY(labels))
                   AND ($5::text IS NULL OR status = $5)
                   AND ($6::text IS NULL OR parent_run_id::text = $6)
                   AND NOT ($7 AND member_id IN (SELECT id FROM agent_runtime.members
                                                 WHERE deleted_at IS NOT NULL))
                 ORDER BY created_at DESC, id LIMIT $4"
            ),
            &[
                &project_id,
                &agent_id,
                &label,
                &limit,
                &status,
                &parent_run_id,
                &shown,
            ],
        )
        .await?;
    Ok(rows.iter().map(scan_run).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_child_carries_its_parents_labels_but_not_its_thread() {
        let parent: Vec<String> = ["chat:7", "thread:chat", "private", "woken", "shift:k"]
            .map(String::from)
            .into();
        assert_eq!(
            child_labels(&parent, &["step:1".into()]).unwrap(),
            ["chat:7", "private", "step:1"]
        );
        assert_eq!(
            child_labels(&parent, &["thread:research".into()]).unwrap(),
            ["chat:7", "private", "thread:research"]
        );
    }
}
