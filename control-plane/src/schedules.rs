//! A project's schedules (RFC 0006): an agent woken at set times, by a
//! cron line in a time zone, each tick a wake like any other, merged into
//! the agent's next shift and held to the project's wake settings. Each is
//! one of agent-shift's schedules, under a key the project and its own key
//! make, and kept here too, so a project lists its own.
//!
//! A tick missed while the server was down is sent on its return; ticks
//! that waited together merge into one shift.

use agent_shift::{Backfill, Schedule as ShiftSchedule};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::GenericClient;

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::budgets::label_ok;
use crate::wakes::{self, Reason, Runtime};

/// What a schedule's ticks wake its agent with, and when.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewSchedule {
    pub agent_id: String,
    /// Five fields: minute, hour, day of month, month, day of week.
    pub cron: String,
    /// An IANA time zone; UTC unless given.
    #[serde(default = "utc")]
    pub time_zone: String,
    /// The task each tick asks for, unless the application prepares the
    /// shift.
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub labels: Vec<String>,
    /// Ask the application, at shift time, what to run.
    #[serde(default)]
    pub prepare: bool,
    /// The application's own, given to it at shift time.
    #[serde(default)]
    pub data: Value,
}

fn utc() -> String {
    "UTC".into()
}

/// A schedule, as kept.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Schedule {
    pub key: String,
    #[serde(flatten)]
    pub wake: NewSchedule,
    #[serde(serialize_with = "crate::time::serialize")]
    pub set_at: DateTime<Utc>,
}

/// agent-shift's key for a project's schedule: unique across projects.
fn shift_key(project_id: &str, key: &str) -> String {
    format!("schedule:{project_id}:{key}")
}

fn check(key: &str, s: &NewSchedule) -> Result<(), Error> {
    if !label_ok(key) {
        return Err(Error::Invalid(
            "a schedule's key is 1 to 100 lower-case letters, digits, :, _, . and -".into(),
        ));
    }
    if s.cron.split_whitespace().count() != 5 {
        return Err(Error::Invalid(
            "a cron line has five fields: minute, hour, day of month, month, day of week".into(),
        ));
    }
    if s.prepare != s.task.trim().is_empty() {
        return Err(Error::Invalid(
            "a schedule wakes with a task, or prepares its shift: one of the two".into(),
        ));
    }
    if s.labels.len() > 8 || !s.labels.iter().all(|l| label_ok(l)) {
        return Err(Error::Invalid(
            "a schedule has at most 8 labels, each 1 to 100 lower-case letters, digits, :, _, . and -"
                .into(),
        ));
    }
    Ok(())
}

/// Sets a schedule under `key`, replacing the one there, recorded as
/// `schedule.set`.
pub async fn put(
    pool: &deadpool_postgres::Pool,
    rt: &Runtime,
    actor: &Actor,
    project_id: &str,
    key: &str,
    s: NewSchedule,
) -> Result<Schedule, Error> {
    check(key, &s)?;
    let mut conn = pool.get().await?;
    crate::agents::agent_member(&**conn, project_id, &s.agent_id).await?;
    let before: Option<String> = conn
        .query_opt(
            "SELECT member_id::text FROM agent_runtime.schedules
             WHERE project_id = $1::text::uuid AND key = $2",
            &[&project_id, &key],
        )
        .await?
        .map(|r| r.get(0));
    let reason = Reason {
        task: s.task.trim().to_string(),
        labels: s.labels.clone(),
        escalation_id: None,
        prepare: s.prepare,
        data: s.data.clone(),
        present: false,
        admit: None,
    };
    let shift = ShiftSchedule::cron(
        &s.agent_id,
        &shift_key(project_id, key),
        s.cron.trim(),
        s.time_zone.trim(),
    )
    .backfill(Backfill::All)
    .reason(serde_json::to_value(&reason).map_err(|e| Error::Invalid(e.to_string()))?);
    // A schedule moved to another agent leaves the first.
    if let Some(old) = before.filter(|a| *a != s.agent_id) {
        rt.remove_schedule(&old, &shift_key(project_id, key))
            .await
            .map_err(wakes::shift_error)?;
    }
    rt.add_schedule(&shift).await.map_err(wakes::shift_error)?;
    let tx = conn.transaction().await?;
    let wake =
        json!({ "task": reason.task, "labels": s.labels, "prepare": s.prepare, "data": s.data });
    tx.execute(
        "INSERT INTO agent_runtime.schedules (project_id, key, member_id, cron, time_zone, wake)
         VALUES ($1::text::uuid, $2, $3::text::uuid, $4, $5, $6)
         ON CONFLICT (project_id, key) DO UPDATE SET member_id = $3::text::uuid, cron = $4,
             time_zone = $5, wake = $6, set_at = now()",
        &[
            &project_id,
            &key,
            &s.agent_id,
            &s.cron.trim(),
            &s.time_zone.trim(),
            &wake,
        ],
    )
    .await?;
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "schedule.set".into(),
            target_kind: "schedule".into(),
            target_id: key.into(),
            data: audit::data(&json!({
                "agent_id": s.agent_id, "cron": s.cron.trim(), "time_zone": s.time_zone.trim(),
                "prepare": s.prepare, "labels": s.labels,
            })),
        },
    )
    .await?;
    tx.commit().await?;
    get(&**conn, project_id, key).await
}

/// Removes a schedule, recorded as `schedule.removed`.
pub async fn remove(
    pool: &deadpool_postgres::Pool,
    rt: &Runtime,
    actor: &Actor,
    project_id: &str,
    key: &str,
) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    let s = get(&**conn, project_id, key).await?;
    rt.remove_schedule(&s.wake.agent_id, &shift_key(project_id, key))
        .await
        .map_err(wakes::shift_error)?;
    let tx = conn.transaction().await?;
    tx.execute(
        "DELETE FROM agent_runtime.schedules WHERE project_id = $1::text::uuid AND key = $2",
        &[&project_id, &key],
    )
    .await?;
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "schedule.removed".into(),
            target_kind: "schedule".into(),
            target_id: key.into(),
            data: audit::data(&json!({ "agent_id": s.wake.agent_id })),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

const COLUMNS: &str = "key, member_id::text, cron, time_zone, wake, set_at";

fn scan(r: &tokio_postgres::Row) -> Schedule {
    let wake: Value = r.get(4);
    Schedule {
        key: r.get(0),
        wake: NewSchedule {
            agent_id: r.get(1),
            cron: r.get(2),
            time_zone: r.get(3),
            task: wake["task"].as_str().unwrap_or_default().to_string(),
            labels: serde_json::from_value(wake["labels"].clone()).unwrap_or_default(),
            prepare: wake["prepare"].as_bool().unwrap_or(false),
            data: wake["data"].clone(),
        },
        set_at: r.get(5),
    }
}

pub async fn get<C: GenericClient>(c: &C, project_id: &str, key: &str) -> Result<Schedule, Error> {
    c.query_opt(
        &format!(
            "SELECT {COLUMNS} FROM agent_runtime.schedules
             WHERE project_id = $1::text::uuid AND key = $2"
        ),
        &[&project_id, &key],
    )
    .await?
    .map(|r| scan(&r))
    .ok_or_else(|| Error::NotFound(format!("schedule {key}")))
}

/// A project's schedules, by key.
pub async fn list<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Schedule>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.schedules
                 WHERE project_id = $1::text::uuid ORDER BY key"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}
