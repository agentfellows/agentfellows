//! Waits and signals (RFC 0038): an agent woken when something it waits
//! for happens, or when it has waited long enough.
//!
//! A wait is set under a key with what the agent is to do then. The server
//! asks agent-shift for a shift on the wait's own lane, `wait:<key>`, that
//! runs nothing and ends waiting for the signal (`Ended::Wait`), so the wait
//! is one of agent-shift's: kept in the database through restarts, and a
//! signal sent before it began is kept and taken at once. A signal, or the
//! timeout, then wakes the agent on that lane; [`resolve`] turns that wake
//! into the wait's task before the shift's gate and run see it.
//!
//! A wait is kept here too, so a project lists its own and the task is
//! known when the signal comes. Keys are the project's: agent-shift's key
//! is `wait:<project>:<key>`.

use std::time::Duration;

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::GenericClient;

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::budgets::label_ok;
use crate::scheduler::{Ask, Received, Work};
use crate::wakes::{Reason, timing};

/// The source of the ask that opens a wait.
pub const SOURCE: &str = "wait";

/// The longest a wait may wait: a year.
const MAX_TIMEOUT: u64 = 365 * 24 * 60 * 60;

/// What a wait wakes its agent with, and how long it waits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewWait {
    pub agent_id: String,
    /// What the agent is to do when the signal comes, unless the
    /// application prepares the shift.
    #[serde(default)]
    pub task: String,
    #[serde(default)]
    pub labels: Vec<String>,
    /// Ask the application, at shift time, what to run.
    #[serde(default)]
    pub prepare: bool,
    /// The application's own, given back with the signal's.
    #[serde(default)]
    pub data: Value,
    /// How long to wait for the signal; none waits until it comes.
    #[serde(default)]
    pub timeout_seconds: Option<u64>,
    /// What the agent is to do if the timeout comes first; none says the
    /// task, and that no signal came.
    #[serde(default)]
    pub timeout_task: Option<String>,
}

/// A wait, as kept.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Wait {
    pub key: String,
    #[serde(flatten)]
    pub wait: NewWait,
    /// `waiting`, `signalled` or `timed_out`.
    pub status: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub set_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub ended_at: Option<DateTime<Utc>>,
}

/// agent-shift's key for a project's wait, and its signal: unique across
/// projects.
pub fn shift_key(project_id: &str, key: &str) -> String {
    format!("wait:{project_id}:{key}")
}

/// The project and the project's key in agent-shift's key.
fn split_key(shift_key: &str) -> Option<(&str, &str)> {
    shift_key.strip_prefix("wait:")?.split_once(':')
}

/// The lane a wait's shifts run on, beside the agent's other work.
fn lane(key: &str) -> String {
    format!("wait:{key}")
}

const KEY_RULE: &str =
    "a wait's key is 1 to 100 lower-case letters, digits, :, _, . and -, such as deploy:v2.4:done";

fn check(key: &str, w: &NewWait) -> Result<(), Error> {
    if !label_ok(key) {
        return Err(Error::Invalid(KEY_RULE.into()));
    }
    if w.prepare != w.task.trim().is_empty() {
        return Err(Error::Invalid(
            "a wait wakes with a task, or prepares its shift: one of the two".into(),
        ));
    }
    if w.task.chars().count() > 20_000
        || w.timeout_task.as_ref().is_some_and(|t| {
            let n = t.trim().chars().count();
            n == 0 || n > 20_000
        })
    {
        return Err(Error::Invalid("a task is 1 to 20,000 characters".into()));
    }
    if w.labels.len() > 8 || !w.labels.iter().all(|l| label_ok(l)) {
        return Err(Error::Invalid(
            "a wait has at most 8 labels, each 1 to 100 lower-case letters, digits, :, _, . and -"
                .into(),
        ));
    }
    if w.timeout_seconds.is_some_and(|s| s == 0 || s > MAX_TIMEOUT) {
        return Err(Error::Invalid(
            "a wait's timeout is 1 second to 365 days".into(),
        ));
    }
    if w.timeout_task.is_some() && w.timeout_seconds.is_none() {
        return Err(Error::Invalid(
            "a timeout task needs timeout_seconds".into(),
        ));
    }
    Ok(())
}

/// Sets a wait under `key`, replacing the one there, recorded as
/// `wait.set`. The wait begins when its shift has run, within seconds; a
/// signal sent before then is kept for it.
pub async fn put(
    pool: &Pool,
    actor: &Actor,
    project_id: &str,
    key: &str,
    w: NewWait,
) -> Result<Wait, Error> {
    check(key, &w)?;
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    crate::agents::agent_member(&*tx, project_id, &w.agent_id).await?;
    let wake = json!({
        "task": w.task.trim(), "labels": w.labels, "prepare": w.prepare, "data": w.data,
    });
    let timeout = w.timeout_seconds.map(|s| s as i64);
    let timeout_task = w.timeout_task.as_deref().map(str::trim);
    tx.execute(
        "INSERT INTO agent_runtime.waits
             (project_id, key, member_id, wake, timeout_seconds, timeout_task, status)
         VALUES ($1::text::uuid, $2, $3::text::uuid, $4, $5, $6, 'waiting')
         ON CONFLICT (project_id, key) DO UPDATE SET member_id = $3::text::uuid, wake = $4,
             timeout_seconds = $5, timeout_task = $6, status = 'waiting', set_at = now(),
             ended_at = NULL",
        &[
            &project_id,
            &key,
            &w.agent_id,
            &wake,
            &timeout,
            &timeout_task,
        ],
    )
    .await?;
    let reason = Reason {
        wait: Some(key.to_string()),
        ..Reason::default()
    };
    let ask = Ask {
        agent: w.agent_id.clone(),
        source: SOURCE.into(),
        reason: serde_json::to_value(&reason).map_err(|e| Error::Invalid(e.to_string()))?,
        key: None,
        lane: lane(key),
        limits: Vec::new(),
        priority: None,
        merge: timing().merge,
    };
    crate::scheduler::intake().ask(&tx, &ask).await?;
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "wait.set".into(),
            target_kind: "wait".into(),
            target_id: key.into(),
            data: audit::data(&json!({
                "agent_id": w.agent_id, "prepare": w.prepare, "labels": w.labels,
                "timeout_seconds": w.timeout_seconds,
            })),
        },
    )
    .await?;
    tx.commit().await?;
    get(&**conn, project_id, key).await
}

/// Removes a wait, recorded as `wait.removed`. A signal or timeout that
/// comes for it later wakes nothing.
pub async fn remove(pool: &Pool, actor: &Actor, project_id: &str, key: &str) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    let w = get(&**conn, project_id, key).await?;
    let tx = conn.transaction().await?;
    tx.execute(
        "DELETE FROM agent_runtime.waits WHERE project_id = $1::text::uuid AND key = $2",
        &[&project_id, &key],
    )
    .await?;
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "wait.removed".into(),
            target_kind: "wait".into(),
            target_id: key.into(),
            data: audit::data(&json!({ "agent_id": w.wait.agent_id })),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Sends the signal `key`, recorded as `signal.sent`, with `data` for the
/// agent. Answers whether a wait took it; one that none has is kept until
/// a wait on its key begins, and sending it again then changes nothing.
pub async fn signal(
    pool: &Pool,
    actor: &Actor,
    project_id: &str,
    key: &str,
    data: &Value,
) -> Result<bool, Error> {
    if !label_ok(key) {
        return Err(Error::Invalid(
            "a signal's key is 1 to 100 lower-case letters, digits, :, _, . and -".into(),
        ));
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let delivered = crate::scheduler::intake()
        .signal(&tx, &shift_key(project_id, key), data, timing().merge)
        .await?;
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "signal.sent".into(),
            target_kind: "signal".into(),
            target_id: key.into(),
            data: audit::data(&json!({ "delivered": delivered })),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(delivered)
}

const COLUMNS: &str =
    "key, member_id::text, wake, timeout_seconds, timeout_task, status, set_at, ended_at";

fn scan(r: &tokio_postgres::Row) -> Wait {
    let wake: Value = r.get(2);
    Wait {
        key: r.get(0),
        wait: NewWait {
            agent_id: r.get(1),
            task: wake["task"].as_str().unwrap_or_default().to_string(),
            labels: serde_json::from_value(wake["labels"].clone()).unwrap_or_default(),
            prepare: wake["prepare"].as_bool().unwrap_or(false),
            data: wake["data"].clone(),
            timeout_seconds: r.get::<_, Option<i64>>(3).map(|s| s as u64),
            timeout_task: r.get(4),
        },
        status: r.get(5),
        set_at: r.get(6),
        ended_at: r.get(7),
    }
}

pub async fn get<C: GenericClient>(c: &C, project_id: &str, key: &str) -> Result<Wait, Error> {
    find(c, project_id, key)
        .await?
        .ok_or_else(|| Error::NotFound(format!("wait {key}")))
}

async fn find<C: GenericClient>(c: &C, project_id: &str, key: &str) -> Result<Option<Wait>, Error> {
    Ok(c.query_opt(
        &format!(
            "SELECT {COLUMNS} FROM agent_runtime.waits
                 WHERE project_id = $1::text::uuid AND key = $2"
        ),
        &[&project_id, &key],
    )
    .await?
    .map(|r| scan(&r)))
}

/// A project's waits, by key.
pub async fn list<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Wait>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.waits
                 WHERE project_id = $1::text::uuid ORDER BY key"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}

/// Whether an ask is a wait's signal or timeout, and for which wait.
fn ended_wait(source: &str, reason: &Value) -> Option<String> {
    if source != "signal" && source != "timeout" {
        return None;
    }
    let key = reason["wait"].as_str()?;
    split_key(key).map(|_| key.to_string())
}

/// What a wait's signal or timeout asks of `agent`, as a wake's reason:
/// the wait's task, with the signal's data. `Ok(None)` for an ask that is
/// not a wait's, and for a wait removed since or another agent's.
pub async fn reason_for<C: GenericClient>(
    c: &C,
    agent: &str,
    source: &str,
    raw: &Value,
) -> Result<Option<(String, String, Reason)>, Error> {
    let Some(full) = ended_wait(source, raw) else {
        return Ok(None);
    };
    let Some((project_id, key)) = split_key(&full) else {
        return Ok(None);
    };
    let Some(w) = find(c, project_id, key).await? else {
        return Ok(None);
    };
    if w.wait.agent_id != agent {
        return Ok(None);
    }
    let signalled = source == "signal";
    let payload = raw["payload"].clone();
    let task = match (signalled, &w.wait.timeout_task) {
        (true, _) if payload.is_null() || w.wait.prepare => w.wait.task.clone(),
        (true, _) => format!(
            "{}\n\nThe signal `{key}` came with:\n{}",
            w.wait.task,
            serde_json::to_string_pretty(&payload).unwrap_or_default()
        ),
        (false, Some(t)) => t.clone(),
        (false, None) if w.wait.prepare => String::new(),
        (false, None) => format!(
            "{}\n\nNo signal `{key}` came before the wait's timeout.",
            w.wait.task
        ),
    };
    let reason = Reason {
        task,
        labels: w.wait.labels.clone(),
        prepare: w.wait.prepare && (signalled || w.wait.timeout_task.is_none()),
        data: json!({
            "wait": key, "data": w.wait.data, "signal": payload, "timed_out": !signalled,
        }),
        ..Reason::default()
    };
    Ok(Some((project_id.to_string(), key.to_string(), reason)))
}

/// The shift with each wait's signal or timeout turned into what the wait
/// asked the agent to do, as a wake's reason; one for a wait removed since
/// is left out. With `mark`, each wait is marked as ended, so it is called
/// with it once, when the shift runs.
pub async fn resolve(pool: &Pool, work: &Work, mark: bool) -> Result<Work, Error> {
    if !work
        .asks
        .iter()
        .any(|a| ended_wait(&a.source, &a.reason).is_some())
    {
        return Ok(work.clone());
    }
    let conn = pool.get().await?;
    let mut asks = Vec::with_capacity(work.asks.len());
    for a in &work.asks {
        if ended_wait(&a.source, &a.reason).is_none() {
            asks.push(a.clone());
            continue;
        }
        let Some((project_id, key, reason)) =
            reason_for(&**conn, &work.agent, &a.source, &a.reason).await?
        else {
            continue;
        };
        if mark {
            let status = if a.source == "signal" {
                "signalled"
            } else {
                "timed_out"
            };
            conn.execute(
                "UPDATE agent_runtime.waits SET status = $3, ended_at = now()
                 WHERE project_id = $1::text::uuid AND key = $2 AND status = 'waiting'",
                &[&project_id, &key, &status],
            )
            .await?;
        }
        asks.push(Received {
            source: a.source.clone(),
            reason: serde_json::to_value(&reason).map_err(|e| Error::Invalid(e.to_string()))?,
            key: a.key.clone(),
        });
    }
    Ok(Work {
        asks,
        ..work.clone()
    })
}

/// The wait a shift is to end in, when one of its asks opens a wait that
/// is still set and waiting: agent-shift's key and the timeout.
pub async fn opened_by<C: GenericClient>(
    c: &C,
    project_id: &str,
    reasons: &[Reason],
) -> Result<Option<(String, Option<Duration>)>, Error> {
    let Some(key) = reasons.iter().rev().find_map(|r| r.wait.as_deref()) else {
        return Ok(None);
    };
    Ok(find(c, project_id, key)
        .await?
        .filter(|w| w.status == "waiting")
        .map(|w| {
            (
                shift_key(project_id, key),
                w.wait.timeout_seconds.map(Duration::from_secs),
            )
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_carry_their_project() {
        let k = shift_key("6f1d", "deploy:v2.4:done");
        assert_eq!(k, "wait:6f1d:deploy:v2.4:done");
        assert_eq!(split_key(&k), Some(("6f1d", "deploy:v2.4:done")));
        assert_eq!(split_key("timer:x"), None);
    }

    #[test]
    fn a_wait_has_a_task_or_prepares() {
        let w = |task: &str, prepare: bool| NewWait {
            agent_id: "a".into(),
            task: task.into(),
            labels: vec![],
            prepare,
            data: Value::Null,
            timeout_seconds: Some(60),
            timeout_task: None,
        };
        assert!(check("deploy:done", &w("Publish.", false)).is_ok());
        assert!(check("deploy:done", &w("", true)).is_ok());
        assert!(check("deploy:done", &w("", false)).is_err());
        assert!(check("deploy:done", &w("Publish.", true)).is_err());
        assert!(check("Deploy Done", &w("Publish.", false)).is_err());
        let mut forever = w("Publish.", false);
        forever.timeout_seconds = Some(0);
        assert!(check("k", &forever).is_err());
        forever.timeout_seconds = None;
        forever.timeout_task = Some("Say so.".into());
        assert!(check("k", &forever).is_err());
    }
}
