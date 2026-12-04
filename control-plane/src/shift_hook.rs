//! The shift hook (RFC 0006): where a project's application is asked, when
//! a shift that prepares is allowed to start, what its runs are. A wake
//! or schedule that says `prepare` carries the application's own `data`
//! instead of a task; only at shift time, perhaps hours after the wake, is
//! it known whether the work is still there and what it is.
//!
//! The server posts the shift's wakes to the hook, signed with the
//! project's webhook secret as webhook tools' calls are, and the
//! application answers the runs to ask for, in order, or `skip` with why.

use std::time::Duration;

use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::gateway;
use crate::outbound::Outbound;

/// How long the application has to answer.
pub const HOOK_TIMEOUT: Duration = Duration::from_secs(30);

/// The most runs one shift may ask for.
pub const MOST_RUNS: usize = 10;

/// A run the application asks a shift for.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedRun {
    pub task: String,
    #[serde(default)]
    pub labels: Vec<String>,
    /// The most it may spend, below what pre-flight leaves.
    #[serde(default)]
    pub budget_usd: Option<f64>,
    #[serde(default)]
    pub tier: Option<i16>,
    /// The tools it may call, of its agent's, in place of all of them
    /// (RFC 0047, as RFC 0043 gives a run asked for directly).
    #[serde(default)]
    pub tools: Option<Vec<String>>,
    /// The skills it is given, of its agent's, in place of all of them.
    #[serde(default)]
    pub skills: Option<Vec<String>>,
}

/// The application's answer.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    #[serde(default)]
    pub runs: Vec<PreparedRun>,
    /// Nothing to run, and why: the shift is done with none.
    #[serde(default)]
    pub skip: Option<String>,
}

/// The project's hook, if set.
pub async fn get<C: GenericClient>(c: &C, project_id: &str) -> Result<Option<String>, Error> {
    Ok(c.query_opt(
        "SELECT url FROM agent_runtime.shift_hooks WHERE project_id = $1::text::uuid",
        &[&project_id],
    )
    .await?
    .map(|r| r.get(0)))
}

/// Sets the hook, recorded as `shift_hook.set`.
pub async fn set(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    url: &str,
) -> Result<String, Error> {
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() > 2000 {
        return Err(Error::Invalid("a hook is an http or https address".into()));
    }
    tx.execute(
        "INSERT INTO agent_runtime.shift_hooks (project_id, url) VALUES ($1::text::uuid, $2)
         ON CONFLICT (project_id) DO UPDATE SET url = $2, set_at = now()",
        &[&project_id, &url],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "shift_hook.set".into(),
            target_kind: "project".into(),
            target_id: project_id.into(),
            data: audit::data(&json!({ "url": url })),
        },
    )
    .await?;
    Ok(url.to_string())
}

/// Removes the hook, recorded as `shift_hook.removed`: a shift that
/// prepares then fails until one is set.
pub async fn remove(tx: &Transaction<'_>, actor: &Actor, project_id: &str) -> Result<(), Error> {
    let n = tx
        .execute(
            "DELETE FROM agent_runtime.shift_hooks WHERE project_id = $1::text::uuid",
            &[&project_id],
        )
        .await?;
    if n == 0 {
        return Err(Error::NotFound("shift hook".into()));
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "shift_hook.removed".into(),
            target_kind: "project".into(),
            target_id: project_id.into(),
            data: audit::data(&json!({})),
        },
    )
    .await?;
    Ok(())
}

/// Asks the application what a shift is to run. Not reached, refused, or
/// answered with something else, the shift fails and agent-shift tries it
/// again.
pub async fn prepare(
    pool: &Pool,
    http: &Outbound,
    project_id: &str,
    body: Value,
) -> Result<Answer, Error> {
    let url = {
        let conn = pool.get().await?;
        get(&**conn, project_id).await?
    }
    .ok_or_else(|| {
        Error::Invalid("this shift prepares, but the project has no shift hook".into())
    })?;
    let answer = gateway::post_signed(
        pool,
        http,
        project_id,
        &url,
        "the shift hook",
        body,
        HOOK_TIMEOUT,
    )
    .await?
    .map_err(Error::Invalid)?;
    let answer: Answer = serde_json::from_value(answer)
        .map_err(|e| Error::Invalid(format!("the shift hook's answer: {e}")))?;
    if answer.skip.is_some() != answer.runs.is_empty() {
        return Err(Error::Invalid(
            "the shift hook answers runs, or skip with why: one of the two".into(),
        ));
    }
    if answer.runs.len() > MOST_RUNS {
        return Err(Error::Invalid(format!(
            "the shift hook asked for {} runs; a shift has at most {MOST_RUNS}",
            answer.runs.len()
        )));
    }
    Ok(answer)
}
