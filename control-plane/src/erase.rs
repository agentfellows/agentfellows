//! Deleting a retired agent for good (RFC 0076): what was kept of it, its
//! settings, its memory, its files and all it was asked and answered, goes
//! and cannot come back.
//!
//! Two things stay. The audit chain, which only grows, keeps its entries
//! about the agent. And the money it spent still counts in budgets and
//! insights: the ledger keeps its entries, and the member's and the runs'
//! rows stay to hang them on, with everything said taken out.
//!
//! The agent's files are elsewhere, so they go first, then the rest in one
//! transaction. A failure on the way leaves the agent retired and in the
//! list, and deleting it again finishes the work.

use deadpool_postgres::Pool;
use serde_json::json;
use tokio_postgres::Transaction;

use agent_lore::{Lore, PgTx};

use crate::Error;
use crate::audit::{self, Actor};
use crate::broker::{self, KnowledgeRemove};
use crate::org::{self, Member};
use crate::{escalations, memory, rooms, scheduler, warm};

/// How long after a run in a sandbox ended its agent may be deleted, in
/// seconds: its last calls and its answer may still be on their way, and
/// would be written after everything else was erased.
const SETTLE_SECONDS: f64 = 60.0;

/// Deletes the retired agent `id` for good, recorded as `member.deleted`.
/// `name` is its name, given again so nobody deletes the wrong one.
pub async fn forever(
    pool: &Pool,
    broker: &broker::Client,
    post: Option<&agent_post::store::Store>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    name: &str,
) -> Result<(), Error> {
    let mut conn = pool.get().await?;
    // Everything that could refuse is asked before anything goes.
    let tx = conn.transaction().await?;
    check(&tx, project_id, id, name).await?;
    let files = files_of(&tx, project_id, id).await?;
    tx.rollback().await?;

    if let Some(files) = files {
        broker.knowledge_remove(&files).await.map_err(|why| {
            Error::Conflict(format!(
                "{name}'s files could not all be removed, so {name} is not deleted yet; \
                 try again: {why}"
            ))
        })?;
    }
    if let Some(store) = post {
        rooms::leave_all(store, project_id, id).await?;
    }

    let tx = conn.transaction().await?;
    let member = check(&tx, project_id, id, name).await?;
    erase(&tx, actor, project_id, &member).await?;
    tx.commit().await?;
    Ok(())
}

/// The agent, when it may be deleted now. Holds the organisation's lock
/// until the transaction ends, so nobody brings it back meanwhile.
async fn check(
    tx: &Transaction<'_>,
    project_id: &str,
    id: &str,
    name: &str,
) -> Result<Member, Error> {
    org::lock(tx, project_id).await?;
    let member = org::member(tx, project_id, id).await?;
    let called = &member.place.name;
    if member.kind != "agent" {
        return Err(Error::Invalid(format!(
            "{called} is a person: only an agent is deleted this way"
        )));
    }
    if member.status != "retired" {
        return Err(Error::Conflict(format!(
            "{called} is {}: retire it first, then delete it",
            member.status
        )));
    }
    if name != called {
        return Err(Error::Invalid(format!(
            "the name given is not this agent's: give {called:?} to delete it"
        )));
    }
    // Its own runs, and those they started for other agents, which would
    // wake it or be told what it was asked.
    let row = tx
        .query_one(
            "WITH RECURSIVE tree (id) AS (
                 SELECT id FROM agent_runtime.runs
                 WHERE project_id = $1::text::uuid AND member_id = $2::text::uuid
                 UNION
                 SELECT c.id FROM agent_runtime.runs c JOIN tree t ON c.parent_run_id = t.id)
             SELECT EXISTS (SELECT 1 FROM agent_runtime.runs r JOIN tree USING (id)
                            WHERE r.status <> 'ended'),
                    EXISTS (SELECT 1 FROM agent_runtime.runs r
                            WHERE r.member_id = $2::text::uuid AND r.session_id IS NOT NULL
                              AND r.ended_at > now() - make_interval(secs => $3)),
                    EXISTS (SELECT 1 FROM agent_runtime.proposals p
                            WHERE p.member_id = $2::text::uuid AND p.status = 'approved'
                              AND p.done_at IS NULL)",
            &[&project_id, &id, &SETTLE_SECONDS],
        )
        .await?;
    let (going, settling, unfinished): (bool, bool, bool) = (row.get(0), row.get(1), row.get(2));
    if going {
        return Err(Error::Conflict(format!(
            "a run of {called}, or one it started, is still going: stop it or let it end first"
        )));
    }
    if unfinished {
        return Err(Error::Conflict(format!(
            "a call of {called} that a person approved is still being made: try again soon"
        )));
    }
    if settling {
        return Err(Error::Conflict(format!(
            "the last run of {called} ended a moment ago: try again in a minute"
        )));
    }
    Ok(member)
}

/// The agent's own folder in the project's files, if it has one.
async fn files_of(
    tx: &Transaction<'_>,
    project_id: &str,
    id: &str,
) -> Result<Option<KnowledgeRemove>, Error> {
    let row = tx
        .query_opt(
            "SELECT k.place, o.folder FROM agent_runtime.file_owners o
             JOIN agent_runtime.knowledge k ON k.project_id = o.project_id
             WHERE o.project_id = $1::text::uuid AND o.agent_id = $2::text::uuid",
            &[&project_id, &id],
        )
        .await?;
    Ok(row.map(|r| KnowledgeRemove {
        project_id: project_id.to_string(),
        place: r.get(0),
        folder: r.get(1),
    }))
}

/// What is kept of an agent beside its runs, removed whole. `$1` is the
/// project and `$2` the agent, as text. In this order: a table goes after
/// those that refer to it.
const GONE: &[&str] = &[
    // What waits for a person, and what they decided.
    "DELETE FROM agent_runtime.escalation_steps WHERE escalation_id IN (
         SELECT id FROM agent_runtime.escalations
         WHERE project_id::text = $1 AND (member_id::text = $2 OR subject_id = $2
            OR subject_id IN (SELECT id::text FROM agent_runtime.runs WHERE member_id::text = $2)
            OR subject_id IN (SELECT id::text FROM agent_runtime.proposals WHERE member_id::text = $2)))",
    "DELETE FROM agent_runtime.escalations
         WHERE project_id::text = $1 AND (member_id::text = $2 OR subject_id = $2
            OR subject_id IN (SELECT id::text FROM agent_runtime.runs WHERE member_id::text = $2)
            OR subject_id IN (SELECT id::text FROM agent_runtime.proposals WHERE member_id::text = $2))",
    "DELETE FROM agent_runtime.proposals WHERE project_id::text = $1 AND member_id::text = $2",
    // Their answers and questions go with them.
    "DELETE FROM agent_runtime.canvases WHERE project_id::text = $1
         AND run_id IN (SELECT id FROM agent_runtime.runs WHERE member_id::text = $2)",
    // Settings, notes and conversations.
    "DELETE FROM agent_runtime.agent_revisions a USING agent_runtime.members m
         WHERE m.id = a.member_id AND m.project_id::text = $1 AND a.member_id::text = $2",
    "DELETE FROM agent_runtime.conversation_summaries
         WHERE project_id::text = $1 AND member_id::text = $2",
    "DELETE FROM agent_runtime.core_notes WHERE project_id::text = $1 AND member_id::text = $2",
    "DELETE FROM agent_runtime.memory_passes WHERE project_id::text = $1 AND member_id::text = $2",
    "DELETE FROM agent_runtime.notes_moved WHERE project_id::text = $1 AND member_id::text = $2",
    "DELETE FROM agent_runtime.room_leads WHERE project_id::text = $1 AND lead_id::text = $2",
    // What would wake it.
    "DELETE FROM agent_runtime.schedules WHERE project_id::text = $1 AND member_id::text = $2",
    "DELETE FROM agent_runtime.timers WHERE project_id::text = $1 AND member_id::text = $2",
    "DELETE FROM agent_runtime.waits WHERE project_id::text = $1 AND member_id::text = $2",
    "DELETE FROM agent_runtime.budgets
         WHERE project_id::text = $1 AND scope = 'member' AND scope_id = $2",
    // Its files' records, its own folder's shares and what it was given of
    // the project's. The folder itself is gone already.
    "DELETE FROM agent_runtime.uploads WHERE project_id::text = $1 AND member_id::text = $2",
    "DELETE FROM agent_runtime.knowledge_areas WHERE project_id::text = $1 AND agent_id::text = $2",
    "DELETE FROM agent_runtime.file_shares
         WHERE project_id::text = $1 AND member_kind = 'agent' AND member_id = $2",
    "DELETE FROM agent_runtime.file_shares s USING agent_runtime.file_owners o
         WHERE o.project_id::text = $1 AND o.agent_id::text = $2 AND s.project_id = o.project_id
           AND (s.folder = o.folder OR starts_with(s.folder, o.folder || '/'))",
    "DELETE FROM agent_runtime.file_restricted s USING agent_runtime.file_owners o
         WHERE o.project_id::text = $1 AND o.agent_id::text = $2 AND s.project_id = o.project_id
           AND (s.folder = o.folder OR starts_with(s.folder, o.folder || '/'))",
    "DELETE FROM agent_runtime.file_folders s USING agent_runtime.file_owners o
         WHERE o.project_id::text = $1 AND o.agent_id::text = $2 AND s.project_id = o.project_id
           AND (s.folder = o.folder OR starts_with(s.folder, o.folder || '/'))",
    "DELETE FROM agent_runtime.knowledge_files f USING agent_runtime.file_owners o
         WHERE o.project_id::text = $1 AND o.agent_id::text = $2 AND f.project_id = o.project_id
           AND starts_with(f.path, o.folder || '/')",
    "DELETE FROM agent_runtime.file_owners WHERE project_id::text = $1 AND agent_id::text = $2",
    // Answers kept for repeated requests hold its settings and its tasks.
    "DELETE FROM agent_runtime.idempotency_keys
         WHERE project_id::text = $1 AND (strpos(response::text, $2) > 0
            OR response->>'run_id' IN (SELECT id::text FROM agent_runtime.runs
                                       WHERE member_id::text = $2))",
    // Retired members who still answer to it, on paper.
    "UPDATE agent_runtime.members SET manager_id = NULL
         WHERE project_id::text = $1 AND manager_id::text = $2",
];

/// Takes what was said out of an agent's runs. What each cost, when it ran
/// and how it ended stay. So do the labels that say where its money
/// counts: a budget's, `woken` for the caps on woken work, and a brief's.
/// The runs are marked as having read outside content, which other runs
/// ask of them and can no longer be worked out.
const RUNS: &str = "UPDATE agent_runtime.runs SET task = '', reason = '', answer = '',
         prompt = NULL, goal = NULL, lane = NULL, own_tools = NULL, own_skills = NULL,
         skill_files = NULL, tool_token_hash = NULL, inputs_token_hash = NULL,
         session_id = NULL, host = NULL, memory_untrusted = true,
         labels = ARRAY(SELECT l FROM unnest(labels) l
                        WHERE l = 'woken' OR starts_with(l, 'brief:')
                           OR l IN (SELECT scope_id FROM agent_runtime.budgets
                                    WHERE project_id::text = $1 AND scope = 'label'))
     WHERE project_id::text = $1 AND member_id::text = $2";

/// Takes the words out of a run's tool calls. That each was made, of which
/// tool and whether it failed stay: a connection's daily limit counts them.
const TOOL_CALLS: &str = "UPDATE agent_runtime.tool_calls
         SET arguments = '{}', result = CASE WHEN result IS NULL THEN NULL ELSE '{}'::jsonb END
     WHERE project_id::text = $1
       AND run_id IN (SELECT id FROM agent_runtime.runs WHERE member_id::text = $2)";

async fn erase(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    member: &Member,
) -> Result<(), Error> {
    let id = member.id.as_str();
    let name = &member.place.name;

    // Its runs' rows before the audit chain's lock: an answer to a canvas
    // takes them in that order, and the other way round the two would wait
    // on each other.
    tx.execute(
        "SELECT 1 FROM agent_runtime.runs
         WHERE project_id::text = $1 AND member_id::text = $2 ORDER BY id FOR UPDATE",
        &[&project_id, &id],
    )
    .await?;
    // Ended through their own functions, which clear a person's notices
    // and end a sandbox's session, and only then taken out.
    let open = tx
        .query(
            "SELECT id::text FROM agent_runtime.escalations
             WHERE project_id::text = $1 AND status = 'open'
               AND (member_id::text = $2 OR subject_id = $2
                OR subject_id IN (SELECT id::text FROM agent_runtime.runs WHERE member_id::text = $2)
                OR subject_id IN (SELECT id::text FROM agent_runtime.proposals
                                  WHERE member_id::text = $2))",
            &[&project_id, &id],
        )
        .await?;
    for r in &open {
        escalations::end(tx, actor, project_id, r.get(0), "its agent was deleted").await?;
    }
    let kept_warm = tx
        .query(
            "SELECT id::text FROM agent_runtime.warm_sandboxes
             WHERE project_id::text = $1 AND member_id::text = $2 AND ended_at IS NULL",
            &[&project_id, &id],
        )
        .await?;
    for r in &kept_warm {
        warm::end(tx, actor, project_id, r.get(0), warm::reason::SETTINGS).await?;
    }
    // The thread names the conversation. Its session's id and host stay
    // until the host is told to end it.
    tx.execute(
        "UPDATE agent_runtime.warm_sandboxes SET thread = '', fit = ''
         WHERE project_id::text = $1 AND member_id::text = $2",
        &[&project_id, &id],
    )
    .await?;

    for sql in GONE {
        tx.execute(*sql, &[&project_id, &id]).await?;
    }
    tx.execute(TOOL_CALLS, &[&project_id, &id]).await?;
    let blanked = tx.execute(RUNS, &[&project_id, &id]).await?;
    Lore::new(PgTx::new(tx))
        .forget_all(&memory::agent_scope(id)?, Some(&memory::actor_name(actor)))
        .await
        .map_err(memory::lore_error)?;

    // Its name is free for another agent. Its group stays, since a group's
    // budget counts the money its members spent.
    tx.execute(
        "UPDATE agent_runtime.members SET name = 'deleted ' || id, deleted_at = now(),
             role_id = NULL, grade_id = NULL, manager_id = NULL
         WHERE project_id::text = $1 AND id::text = $2",
        &[&project_id, &id],
    )
    .await?;
    audit::record(
        tx,
        project_id,
        actor,
        "member.deleted",
        "member",
        id,
        json!({ "name": name, "runs": blanked }),
    )
    .await?;
    // Last: no agent's work starts between this and the commit.
    if !scheduler::intake().forget(tx, id).await? {
        return Err(Error::Conflict(format!(
            "{name} is still finishing its last piece of work: try again in a minute"
        )));
    }
    Ok(())
}
