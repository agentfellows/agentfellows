//! A project's timers (RFC 0038): an agent woken once, at a set time, a
//! wake like any other when it comes, merged into the agent's next shift
//! and held to the project's wake settings. Each is one of agent-shift's
//! timers, kept in the database through restarts, under a key the project
//! and its own key make, and kept here too, so a project lists its own.
//!
//! A timer whose time passed while the server was down wakes the agent on
//! its return.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::GenericClient;

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::budgets::label_ok;
use crate::scheduler::Once;
use crate::wakes::{Reason, Runtime};

/// What a timer wakes its agent with, and when.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewTimer {
    pub agent_id: String,
    /// When, as an RFC 3339 time; one already past wakes the agent now.
    #[serde(
        serialize_with = "crate::time::serialize",
        deserialize_with = "crate::time::deserialize"
    )]
    pub at: DateTime<Utc>,
    /// The task it asks for, unless the application prepares the shift.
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

/// A timer, as kept.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Timer {
    pub key: String,
    #[serde(flatten)]
    pub wake: NewTimer,
    #[serde(serialize_with = "crate::time::serialize")]
    pub set_at: DateTime<Utc>,
}

/// agent-shift's key for a project's timer: unique across projects.
fn shift_key(project_id: &str, key: &str) -> String {
    format!("timer:{project_id}:{key}")
}

fn check(key: &str, t: &NewTimer) -> Result<(), Error> {
    if !label_ok(key) {
        return Err(Error::Invalid(
            "a timer's key is 1 to 100 lower-case letters, digits, :, _, . and -".into(),
        ));
    }
    if t.prepare != t.task.trim().is_empty() {
        return Err(Error::Invalid(
            "a timer wakes with a task, or prepares its shift: one of the two".into(),
        ));
    }
    if t.task.chars().count() > 20_000 {
        return Err(Error::Invalid("a task is 1 to 20,000 characters".into()));
    }
    if t.labels.len() > 8 || !t.labels.iter().all(|l| label_ok(l)) {
        return Err(Error::Invalid(
            "a timer has at most 8 labels, each 1 to 100 lower-case letters, digits, :, _, . and -"
                .into(),
        ));
    }
    Ok(())
}

/// Sets a timer under `key`, replacing the one there, recorded as
/// `timer.set`.
pub async fn put(
    pool: &deadpool_postgres::Pool,
    rt: &Runtime,
    actor: &Actor,
    project_id: &str,
    key: &str,
    t: NewTimer,
) -> Result<Timer, Error> {
    check(key, &t)?;
    let mut conn = pool.get().await?;
    crate::agents::agent_member(&**conn, project_id, &t.agent_id).await?;
    let before: Option<String> = conn
        .query_opt(
            "SELECT member_id::text FROM agent_runtime.timers
             WHERE project_id = $1::text::uuid AND key = $2",
            &[&project_id, &key],
        )
        .await?
        .map(|r| r.get(0));
    let reason = Reason {
        task: t.task.trim().to_string(),
        labels: t.labels.clone(),
        prepare: t.prepare,
        data: t.data.clone(),
        ..Reason::default()
    };
    // A timer moved to another agent leaves the first.
    if let Some(old) = before.filter(|a| *a != t.agent_id) {
        rt.remove_once(&old, &shift_key(project_id, key)).await?;
    }
    rt.set_once(&Once {
        agent: t.agent_id.clone(),
        key: shift_key(project_id, key),
        at: t.at.into(),
        reason: serde_json::to_value(&reason).map_err(|e| Error::Invalid(e.to_string()))?,
        lane: String::new(),
    })
    .await?;
    let tx = conn.transaction().await?;
    let wake =
        json!({ "task": reason.task, "labels": t.labels, "prepare": t.prepare, "data": t.data });
    tx.execute(
        "INSERT INTO agent_runtime.timers (project_id, key, member_id, at, wake)
         VALUES ($1::text::uuid, $2, $3::text::uuid, $4, $5)
         ON CONFLICT (project_id, key) DO UPDATE SET member_id = $3::text::uuid, at = $4,
             wake = $5, set_at = now()",
        &[&project_id, &key, &t.agent_id, &t.at, &wake],
    )
    .await?;
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "timer.set".into(),
            target_kind: "timer".into(),
            target_id: key.into(),
            data: audit::data(&json!({
                "agent_id": t.agent_id, "at": crate::gojson::time(&t.at),
                "prepare": t.prepare, "labels": t.labels,
            })),
        },
    )
    .await?;
    tx.commit().await?;
    get(&**conn, project_id, key).await
}

/// Removes a timer that has not come yet, recorded as `timer.removed`.
pub async fn remove(
    pool: &deadpool_postgres::Pool,
    rt: &Runtime,
    actor: &Actor,
    project_id: &str,
    key: &str,
) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    let t = get(&**conn, project_id, key).await?;
    rt.remove_once(&t.wake.agent_id, &shift_key(project_id, key))
        .await?;
    let tx = conn.transaction().await?;
    tx.execute(
        "DELETE FROM agent_runtime.timers WHERE project_id = $1::text::uuid AND key = $2",
        &[&project_id, &key],
    )
    .await?;
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "timer.removed".into(),
            target_kind: "timer".into(),
            target_id: key.into(),
            data: audit::data(&json!({ "agent_id": t.wake.agent_id })),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

const COLUMNS: &str = "key, member_id::text, at, wake, set_at";

fn scan(r: &tokio_postgres::Row) -> Timer {
    let wake: Value = r.get(3);
    Timer {
        key: r.get(0),
        wake: NewTimer {
            agent_id: r.get(1),
            at: r.get(2),
            task: wake["task"].as_str().unwrap_or_default().to_string(),
            labels: serde_json::from_value(wake["labels"].clone()).unwrap_or_default(),
            prepare: wake["prepare"].as_bool().unwrap_or(false),
            data: wake["data"].clone(),
        },
        set_at: r.get(4),
    }
}

/// A timer that has not come yet.
pub async fn get<C: GenericClient>(c: &C, project_id: &str, key: &str) -> Result<Timer, Error> {
    c.query_opt(
        &format!(
            "SELECT {COLUMNS} FROM agent_runtime.timers
             WHERE project_id = $1::text::uuid AND key = $2 AND at > now()"
        ),
        &[&project_id, &key],
    )
    .await?
    .map(|r| scan(&r))
    .ok_or_else(|| Error::NotFound(format!("timer {key}")))
}

/// A project's timers that have not come yet, soonest first.
pub async fn list<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Timer>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.timers
                 WHERE project_id = $1::text::uuid AND at > now() ORDER BY at, key"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}
