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
use crate::agents::{self, Agent};
use crate::audit::{self, Actor, Entry};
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
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Run {
    pub id: String,
    pub agent_id: String,
    pub revision: Option<i32>,
    pub task: String,
    /// `queued`, `running` or `ended`.
    pub status: String,
    /// When ended: `done`, `error`, `stopped`, `refused`, `breaker`,
    /// `budget` (it spent its budget), `lost` (its session was lost) or
    /// `time` (it reached its time limit, RFC 0039).
    pub outcome: Option<String>,
    /// Why it was refused or stopped, in words.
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
}

const RUN_COLUMNS: &str = "id::text, member_id::text, revision, task, status, outcome, reason,
     budget_usd, model, profile_id::text, harness, session_id, created_at, started_at, ended_at,
     project_id::text, last_seq, answer,
     (SELECT coalesce(sum(l.cost_usd), 0)::float8 FROM agent_runtime.ledger_entries l
      WHERE l.run_id = agent_runtime.runs.id), labels, lane, admitted, run_minutes";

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
/// run not yet ended, each recorded as `run.stopped`.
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
                "stopped",
                "the kill switch was set",
            )
            .await?;
        }
    }
    Ok(hold)
}

/// Clears a hold, recorded as `hold.cleared`.
pub async fn clear_hold(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
) -> Result<(), Error> {
    lock(tx, project_id).await?;
    let n = tx
        .execute(
            "UPDATE agent_runtime.holds SET cleared_at = now()
             WHERE project_id = $1::text::uuid AND id::text = $2 AND cleared_at IS NULL",
            &[&project_id, &id],
        )
        .await?;
    if n == 0 {
        return Err(Error::NotFound("hold in force".into()));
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

async fn record(
    tx: &Transaction<'_>,
    project_id: &str,
    actor: &Actor,
    action: &str,
    kind: &str,
    id: &str,
    data: serde_json::Value,
) -> Result<(), Error> {
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: action.into(),
            target_kind: kind.into(),
            target_id: id.into(),
            data: audit::data(&data),
        },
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
             WHERE member_id::text = $1 AND created_at >= $2 AND outcome IS DISTINCT FROM 'refused'",
            &[&agent.member.id, &ledger::start_of_day(now)],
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
    if !(0..=5).contains(&t) {
        return Err(Error::Invalid("a tier is T0 to T5".into()));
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
/// for its session, or ends it as `refused` with the reason. Recorded as
/// `run.requested`, and `run.refused` when held. `inputs` are uploads
/// the run is given (RFC 0022); a refused run is given none, so they can
/// be given to the next.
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
) -> Result<Run, Error> {
    let task = task.trim();
    if task.is_empty() || task.chars().count() > 20_000 {
        return Err(Error::Invalid("a task is 1 to 20,000 characters".into()));
    }
    if labels.len() > 10 || !labels.iter().all(|l| budgets::label_ok(l)) {
        return Err(Error::Invalid(
            "a run has at most 10 labels, each 1 to 100 lower-case letters, digits, :, _, . and -"
                .into(),
        ));
    }
    lock(tx, project_id).await?;
    let agent = agents::get(tx, project_id, agent_id).await?;
    check_limits(tx, project_id, &agent, limits).await?;
    let now = Utc::now();
    // Checked before the run is written, so it does not count against
    // its own day.
    let held = preflight(tx, project_id, &agent, labels, now).await?;
    let mut budget = run_budget(tx, project_id, &agent, labels, now).await?;
    if let Some(cap) = limits.budget_usd {
        budget = budget.min(cap);
    }
    let (model, profile_id, harness) = model_of(tx, project_id, &agent, limits.tier).await?;
    let row = tx
        .query_one(
            &format!(
                "INSERT INTO agent_runtime.runs (project_id, member_id, revision, task, status, budget_usd,
                     model, profile_id, harness, created_by_kind, created_by_id, labels, run_minutes)
                 VALUES ($1::text::uuid, $2::text::uuid, $3, $4, 'queued', $5, $6, $7::text::uuid, $8, $9, $10, $11, $12)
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
        data
    })
    .await?;
    match held {
        None => {
            crate::uploads::give(tx, actor, project_id, agent_id, &run.id, inputs).await?;
            Ok(run)
        }
        Some(why) => end(tx, actor, project_id, &run.id, "refused", &why).await,
    }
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
pub async fn end(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    outcome: &str,
    reason: &str,
) -> Result<Run, Error> {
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
            Ok(run)
        }
        None => get(tx, project_id, id).await,
    }
}

/// Stops one run, leaving its agent as it is.
pub async fn stop(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
) -> Result<Run, Error> {
    get(tx, project_id, id).await?;
    let who = format!("stopped by {}:{}", actor.kind, actor.id);
    end(tx, actor, project_id, id, "stopped", &who).await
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
    let rows = c
        .query(
            &format!(
                "SELECT {RUN_COLUMNS} FROM agent_runtime.runs
                 WHERE project_id = $1::text::uuid AND ($2::text IS NULL OR member_id::text = $2)
                   AND ($3::text IS NULL OR $3 = ANY(labels))
                   AND ($5::text IS NULL OR status = $5)
                 ORDER BY created_at DESC, id LIMIT $4"
            ),
            &[&project_id, &agent_id, &label, &limit, &status],
        )
        .await?;
    Ok(rows.iter().map(scan_run).collect())
}
