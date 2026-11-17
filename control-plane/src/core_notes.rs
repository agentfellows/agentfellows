//! An agent's core notes (RFC 0014 step 3): a short block of its own,
//! always in its prompt, which the agent and a person may edit, such as a
//! person's preferences or the current focus. Memory gives notes chosen by
//! relevance; these are given every time.
//!
//! An agent writes them with the library tool `core_notes_set`, unless its
//! run has read content from outside: a stranger's words must never become
//! part of what every later run is told. A person writes them through the
//! API. Each change is in the audit chain, with its size, never its text.

use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::runs::Run;

/// The most characters of an agent's core notes.
pub const MAX_CHARS: usize = 2_000;

/// An agent's core notes, and who last changed them.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CoreNotes {
    pub text: String,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub updated_at: Option<chrono::DateTime<chrono::Utc>>,
    pub updated_by: Option<Actor>,
}

/// `agent`'s core notes: empty when it has none.
pub async fn of<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: &str,
) -> Result<CoreNotes, Error> {
    let row = c
        .query_opt(
            "SELECT text, updated_at, by_kind, by_id FROM agent_runtime.core_notes
             WHERE project_id::text = $1 AND member_id::text = $2",
            &[&project_id, &agent_id],
        )
        .await?;
    Ok(match row {
        Some(r) => CoreNotes {
            text: r.get(0),
            updated_at: Some(r.get(1)),
            updated_by: Some(Actor {
                kind: r.get(2),
                id: r.get(3),
            }),
        },
        None => CoreNotes {
            text: String::new(),
            updated_at: None,
            updated_by: None,
        },
    })
}

/// Replaces `agent`'s core notes with `text`, empty to clear them.
/// Recorded as `core_notes.set`, with the sizes before and after.
pub async fn set(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    agent_id: &str,
    text: &str,
) -> Result<CoreNotes, Error> {
    let text = text.trim();
    if text.chars().count() > MAX_CHARS {
        return Err(Error::Invalid(format!(
            "core notes are at most {MAX_CHARS} characters; keep what every run needs"
        )));
    }
    crate::agents::get(tx, project_id, agent_id).await?;
    let before = of(tx, project_id, agent_id).await?;
    tx.execute(
        "INSERT INTO agent_runtime.core_notes (project_id, member_id, text, by_kind, by_id)
         VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5)
         ON CONFLICT (project_id, member_id) DO UPDATE
             SET text = EXCLUDED.text, by_kind = EXCLUDED.by_kind, by_id = EXCLUDED.by_id,
                 updated_at = now()",
        &[&project_id, &agent_id, &text, &actor.kind, &actor.id],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "core_notes.set".into(),
            target_kind: "agent".into(),
            target_id: agent_id.into(),
            data: audit::data(&json!({
                "chars_before": before.text.chars().count(),
                "chars_after": text.chars().count(),
            })),
        },
    )
    .await?;
    of(tx, project_id, agent_id).await
}

/// The project's notes (RFC 0031): one block every run of every agent in
/// the project is given, before the agent's own core notes, such as who
/// the people the agents work for are and how they like work done. Only a
/// person writes them: they reach every agent. Empty when there are none.
pub async fn project<C: GenericClient>(c: &C, project_id: &str) -> Result<CoreNotes, Error> {
    let row = c
        .query_opt(
            "SELECT text, updated_at, by_kind, by_id FROM agent_runtime.project_notes
             WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?;
    Ok(match row {
        Some(r) => CoreNotes {
            text: r.get(0),
            updated_at: Some(r.get(1)),
            updated_by: Some(Actor {
                kind: r.get(2),
                id: r.get(3),
            }),
        },
        None => CoreNotes {
            text: String::new(),
            updated_at: None,
            updated_by: None,
        },
    })
}

/// Replaces the project's notes with `text`, empty to clear them.
/// Recorded as `project_notes.set`, with the sizes before and after.
pub async fn set_project(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    text: &str,
) -> Result<CoreNotes, Error> {
    let text = text.trim();
    if text.chars().count() > MAX_CHARS {
        return Err(Error::Invalid(format!(
            "the project's notes are at most {MAX_CHARS} characters; keep what every run needs"
        )));
    }
    let before = project(tx, project_id).await?;
    tx.execute(
        "INSERT INTO agent_runtime.project_notes (project_id, text, by_kind, by_id)
         VALUES ($1::text::uuid, $2, $3, $4)
         ON CONFLICT (project_id) DO UPDATE
             SET text = EXCLUDED.text, by_kind = EXCLUDED.by_kind, by_id = EXCLUDED.by_id,
                 updated_at = now()",
        &[&project_id, &text, &actor.kind, &actor.id],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "project_notes.set".into(),
            target_kind: "project".into(),
            target_id: project_id.into(),
            data: audit::data(&json!({
                "chars_before": before.text.chars().count(),
                "chars_after": text.chars().count(),
            })),
        },
    )
    .await?;
    project(tx, project_id).await
}

/// The project's notes as a run's prompt carries them: empty when there
/// are none.
pub fn project_text(notes: &str) -> String {
    let notes = notes.trim();
    if notes.is_empty() {
        return String::new();
    }
    format!(
        "## About the people you work for\n\nWritten by them for every agent, given to every run:\n{notes}"
    )
}

/// The core notes as a run's prompt carries them: empty when there are
/// none.
pub fn text(notes: &str) -> String {
    let notes = notes.trim();
    if notes.is_empty() {
        return String::new();
    }
    format!(
        "## Your core notes\n\nYour own standing notes, kept by you and the people you work for, given to every run:\n{notes}"
    )
}

#[derive(Deserialize)]
struct Set {
    text: String,
}

/// `core_notes_set`: the run's agent replaces its own core notes, unless
/// the run has read content from outside.
pub async fn set_by_run(
    pool: &Pool,
    run: &Run,
    arguments: &Value,
) -> Result<Result<Value, String>, Error> {
    let s: Set = match serde_json::from_value(arguments.clone()) {
        Ok(s) => s,
        Err(e) => return Ok(Err(format!("core_notes_set's arguments: {e}"))),
    };
    let mut conn = pool.get().await?;
    if crate::memory::tainted(&**conn, run).await? {
        return Ok(Err(
            "a run that read content from outside may not change your core notes: they are given to every later run"
                .into(),
        ));
    }
    let agent = Actor {
        kind: "agent".into(),
        id: run.agent_id.clone(),
    };
    let tx = conn.transaction().await?;
    match set(&tx, &agent, &run.project_id, &run.agent_id, &s.text).await {
        Ok(notes) => {
            tx.commit().await?;
            Ok(Ok(json!({ "chars": notes.text.chars().count() })))
        }
        Err(Error::Invalid(why)) => Ok(Err(why)),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_notes_read_as_the_agents_own() {
        assert_eq!(text("  "), "");
        let t = text("Rosa reads answers on her phone: keep them short.");
        assert!(t.starts_with("## Your core notes"));
        assert!(t.ends_with("keep them short."));
    }
}
