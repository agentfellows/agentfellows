//! Warm sandboxes (RFC 0069): a sandbox kept after a run for a few
//! minutes of quiet, for the next run of the same agent in the same
//! thread. The next run starts in it as a turn of the same agent-workspace
//! session (agent-workspace's RFC 0032): the harness starts again with the
//! run's own prompt, tokens, budget and time limit, and finds the files
//! the run before left.
//!
//! A thread is a conversation, `thread:<name>` (the runs of one agent with
//! the same `thread:` label, RFC 0014), or a tree, `lane:<lane>` (a lead's
//! runs on its lane, woken with its children's answers, RFC 0041). A run
//! takes a warm sandbox only when it is of the same agent, thread and
//! settings revision, and has the same harness, model, profile, own tools
//! and own skills: its `fit`.
//!
//! The database says which sandboxes are warm; ending one marks it ended
//! at once, in the caller's transaction where there is one, and the worker
//! then tells agent-workspace ([`tell_ended`]). Each change is in the
//! audit chain: `sandbox.kept`, `sandbox.reused` and `sandbox.ended`.

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::agents;
use crate::audit::{self, Actor, Entry};
use crate::profiles::{self, KeyLookup};
use crate::runs::Run;

/// How many warm sandboxes a project holds when it does not say.
pub const MAX_WARM: i32 = 4;

/// The most a project may set.
pub const MAX_WARM_LIMIT: i32 = 100;

/// How long a warm sandbox serves turns, from its first (RFC 0069
/// section 5): a busy conversation still moves to a fresh sandbox now and
/// then.
pub const LIFE_MINUTES: i64 = 60;

/// Why a warm sandbox ended. A module of constants, so a misspelt reason
/// fails to build.
pub mod reason {
    /// Its quiet minutes ran out with no turn.
    pub const QUIET: &str = "quiet";
    /// Its life ran out.
    pub const LIFE: &str = "life";
    /// Its agent's settings changed, or the agent was retired.
    pub const SETTINGS: &str = "settings";
    /// The kill switch was set.
    pub const KILL: &str = "kill";
    /// A run needed its place or the machine's memory.
    pub const ROOM: &str = "room";
    /// The project's limit, or a newer warm sandbox of the same thread.
    pub const LIMIT: &str = "limit";
    /// A person or an application ended it.
    pub const PERSON: &str = "person";
    /// It could not take a run: agent-workspace refused the turn or its
    /// host did not answer.
    pub const REFUSED: &str = "refused";
    /// The run in it did not complete, which ends its session.
    pub const FAILED: &str = "failed";
}

/// Who ends a warm sandbox that the server ends itself.
fn system() -> Actor {
    crate::sessions::system()
}

/// A warm sandbox, as the API shows it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct WarmSandbox {
    pub id: String,
    pub agent_id: String,
    /// `thread:<name>` for a conversation, `lane:<lane>` for a tree.
    pub thread: String,
    /// The run that last had it, or has it now when `busy`.
    pub last_run_id: String,
    pub host: String,
    /// Whether a run is taking a turn in it now.
    pub busy: bool,
    /// The runs it has served, its first included.
    pub turns: i32,
    /// Whether a run in it read outside content: every later run in it is
    /// treated as having read some (RFC 0050).
    pub outside: bool,
    /// When it ends with no turn: its quiet minutes or its life, whichever
    /// comes first.
    #[serde(serialize_with = "crate::time::serialize")]
    pub ends_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(skip)]
    pub session_id: String,
    #[serde(skip)]
    pub project_id: String,
}

const COLUMNS: &str = "id::text, member_id::text, thread, last_run_id::text, host, busy, turns,
     outside, least(idle_until, life_ends_at), created_at, session_id, project_id::text";

fn scan(r: &tokio_postgres::Row) -> WarmSandbox {
    WarmSandbox {
        id: r.get(0),
        agent_id: r.get(1),
        thread: r.get(2),
        last_run_id: r.get(3),
        host: r.get(4),
        busy: r.get(5),
        turns: r.get(6),
        outside: r.get(7),
        ends_at: r.get(8),
        created_at: r.get(9),
        session_id: r.get(10),
        project_id: r.get(11),
    }
}

/// A project's warm sandboxes, newest first.
pub async fn list<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<WarmSandbox>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.warm_sandboxes
                 WHERE project_id = $1::text::uuid AND ended_at IS NULL ORDER BY created_at DESC, id"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}

/// A project's settings for warm sandboxes, as the API shows and takes
/// them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WarmSettings {
    /// The most warm sandboxes the project holds at once; 0 keeps none.
    #[serde(default = "max_warm")]
    pub max_warm: i32,
}

fn max_warm() -> i32 {
    MAX_WARM
}

impl Default for WarmSettings {
    fn default() -> WarmSettings {
        WarmSettings { max_warm: MAX_WARM }
    }
}

/// A project's settings, the defaults when it set none.
pub async fn settings<C: GenericClient>(c: &C, project_id: &str) -> Result<WarmSettings, Error> {
    let row = c
        .query_opt(
            "SELECT max_warm FROM agent_runtime.warm_settings WHERE project_id = $1::text::uuid",
            &[&project_id],
        )
        .await?;
    Ok(match row {
        Some(r) => WarmSettings { max_warm: r.get(0) },
        None => WarmSettings::default(),
    })
}

/// Sets a project's settings, recorded as `warm_settings.set`. A lower
/// limit ends the oldest warm sandboxes over it.
pub async fn set_settings(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    s: &WarmSettings,
) -> Result<WarmSettings, Error> {
    if !(0..=MAX_WARM_LIMIT).contains(&s.max_warm) {
        return Err(Error::Invalid(format!("max_warm is 0 to {MAX_WARM_LIMIT}")));
    }
    tx.execute(
        "INSERT INTO agent_runtime.warm_settings (project_id, max_warm, updated_at)
         VALUES ($1::text::uuid, $2, now())
         ON CONFLICT (project_id) DO UPDATE SET max_warm = $2, updated_at = now()",
        &[&project_id, &s.max_warm],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "warm_settings.set".into(),
            target_kind: "project".into(),
            target_id: project_id.into(),
            data: audit::data(s),
        },
    )
    .await?;
    over_limit(tx, project_id, s.max_warm, None).await?;
    settings(tx, project_id).await
}

/// The thread a run's sandbox may be kept for, if its agent keeps one:
/// its conversation, else, when the agent keeps them for trees, its lane.
/// A summary run, a talk session and an agent with `warm: 0` keep none.
pub fn thread_of(settings: &agents::Settings, run: &Run) -> Option<String> {
    if agents::warm(settings) <= 0
        || run.harness.as_deref() == Some(crate::sessions::TALK)
        || crate::conversation::is_summary(run)
    {
        return None;
    }
    let conversation = run
        .labels
        .iter()
        .find_map(|l| l.strip_prefix(crate::memory::THREAD_LABEL));
    if let Some(name) = conversation
        && agents::warm_for(settings, agents::WARM_CONVERSATIONS)
    {
        return Some(format!("thread:{name}"));
    }
    match &run.lane {
        Some(lane) if agents::warm_for(settings, agents::WARM_TREES) => {
            Some(format!("lane:{lane}"))
        }
        _ => None,
    }
}

/// What else a run must have to take a warm sandbox: the harness, model
/// and profile its session was made for, and its own tools and skills
/// (RFC 0043).
pub fn fit(run: &Run) -> String {
    json!([
        run.harness,
        run.model,
        run.profile_id,
        run.tools,
        run.skills
    ])
    .to_string()
}

/// A warm sandbox a run has taken: where its session is, and the turn the
/// run is in it.
#[derive(Clone, Debug)]
pub struct Taken {
    pub id: String,
    pub session_id: String,
    pub host: String,
    pub turn: i32,
    /// The run whose sandbox it was.
    pub warm_from: String,
}

/// Takes the newest idle warm sandbox that fits the run, if there is one:
/// marked busy with it, the run marked as starting in it, recorded as
/// `sandbox.reused`. A run in a sandbox where an earlier run read outside
/// content is treated as having read some (RFC 0050).
pub async fn take(
    tx: &Transaction<'_>,
    run: &Run,
    revision: i32,
    thread: &str,
) -> Result<Option<Taken>, Error> {
    let row = tx
        .query_opt(
            "UPDATE agent_runtime.warm_sandboxes w SET busy = true, turns = turns + 1,
                 last_run_id = $5::text::uuid
             FROM (SELECT id, last_run_id FROM agent_runtime.warm_sandboxes
                   WHERE project_id = $1::text::uuid AND member_id = $2::text::uuid AND thread = $3
                     AND revision = $4 AND fit = $6 AND ended_at IS NULL AND NOT busy
                     AND least(idle_until, life_ends_at) > now() + interval '5 seconds'
                   ORDER BY created_at DESC LIMIT 1 FOR UPDATE SKIP LOCKED) old
             WHERE w.id = old.id
             RETURNING w.id::text, w.session_id, w.host, w.turns, old.last_run_id::text, w.outside",
            &[
                &run.project_id,
                &run.agent_id,
                &thread,
                &revision,
                &run.id,
                &fit(run),
            ],
        )
        .await?;
    let Some(r) = row else {
        return Ok(None);
    };
    let taken = Taken {
        id: r.get(0),
        session_id: r.get(1),
        host: r.get(2),
        turn: r.get(3),
        warm_from: r.get(4),
    };
    let outside: bool = r.get(5);
    tx.execute(
        "UPDATE agent_runtime.runs SET warm_from = $2::text::uuid, session_turn = $3,
             warm_outside = $4, memory_untrusted = memory_untrusted OR $4, host = $5
         WHERE id::text = $1",
        &[
            &run.id,
            &taken.warm_from,
            &taken.turn,
            &outside,
            &taken.host,
        ],
    )
    .await?;
    audit::append(
        tx,
        &run.project_id,
        Entry {
            actor: system(),
            action: "sandbox.reused".into(),
            target_kind: "warm_sandbox".into(),
            target_id: taken.id.clone(),
            data: audit::data(&json!({ "run_id": run.id, "warm_from": taken.warm_from })),
        },
    )
    .await?;
    Ok(Some(taken))
}

/// What a run leaves when its turn completed and its session waits idle.
pub struct Kept<'a> {
    pub run: &'a Run,
    pub revision: i32,
    pub thread: &'a str,
    pub session_id: &'a str,
    pub host: &'a str,
    /// Whether the run read outside content (RFC 0050).
    pub outside: bool,
    pub idle_until: DateTime<Utc>,
    pub life_ends_at: DateTime<Utc>,
}

/// Keeps a run's sandbox warm for its thread, recorded as `sandbox.kept`,
/// and answers whether it did. It ends the thread's older idle warm
/// sandboxes, and the project's oldest when one more passes its limit. A
/// project that keeps none keeps nothing.
pub async fn keep(tx: &Transaction<'_>, k: &Kept<'_>) -> Result<bool, Error> {
    let project = &k.run.project_id;
    let max = settings(tx, project).await?.max_warm;
    if max == 0 {
        return Ok(false);
    }
    let until = k.idle_until.min(k.life_ends_at);
    let updated = tx
        .query_opt(
            "UPDATE agent_runtime.warm_sandboxes SET busy = false, idle_until = $2,
                 life_ends_at = $3, outside = outside OR $4
             WHERE session_id = $1 AND ended_at IS NULL RETURNING id::text",
            &[&k.session_id, &k.idle_until, &k.life_ends_at, &k.outside],
        )
        .await?;
    let id: String = match updated {
        Some(r) => r.get(0),
        None => tx
            .query_one(
                "INSERT INTO agent_runtime.warm_sandboxes (project_id, member_id, revision, thread,
                     fit, host, session_id, last_run_id, outside, idle_until, life_ends_at)
                 VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5, $6, $7, $8::text::uuid, $9, $10, $11)
                 RETURNING id::text",
                &[
                    project,
                    &k.run.agent_id,
                    &k.revision,
                    &k.thread,
                    &fit(k.run),
                    &k.host,
                    &k.session_id,
                    &k.run.id,
                    &k.outside,
                    &k.idle_until,
                    &k.life_ends_at,
                ],
            )
            .await?
            .get(0),
    };
    audit::append(
        tx,
        project,
        Entry {
            actor: system(),
            action: "sandbox.kept".into(),
            target_kind: "warm_sandbox".into(),
            target_id: id.clone(),
            data: audit::data(&json!({
                "run_id": k.run.id, "until": crate::gojson::time(&until),
            })),
        },
    )
    .await?;
    // When two runs of a thread each left a sandbox, the newer is kept.
    let older = tx
        .query(
            "SELECT id::text FROM agent_runtime.warm_sandboxes
             WHERE project_id = $1::text::uuid AND member_id = $2::text::uuid AND thread = $3
               AND ended_at IS NULL AND NOT busy AND id::text <> $4",
            &[project, &k.run.agent_id, &k.thread, &id],
        )
        .await?;
    for r in older {
        end(tx, &system(), project, r.get(0), reason::LIMIT).await?;
    }
    over_limit(tx, project, max, Some(&id)).await?;
    Ok(true)
}

/// Ends the oldest idle warm sandboxes of a project over `max`, sparing
/// `keep`.
async fn over_limit(
    tx: &Transaction<'_>,
    project_id: &str,
    max: i32,
    keep: Option<&str>,
) -> Result<(), Error> {
    let rows = tx
        .query(
            "SELECT id::text FROM agent_runtime.warm_sandboxes
             WHERE project_id = $1::text::uuid AND ended_at IS NULL AND NOT busy
             ORDER BY (id::text = $2) DESC, created_at DESC, id",
            &[&project_id, &keep.unwrap_or("")],
        )
        .await?;
    for r in rows.iter().skip(max.max(0) as usize) {
        end(tx, &system(), project_id, r.get(0), reason::LIMIT).await?;
    }
    Ok(())
}

/// Ends a warm sandbox, recorded as `sandbox.ended` with its reason;
/// agent-workspace is told by the worker. Answers whether it was warm.
pub async fn end(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    why: &str,
) -> Result<bool, Error> {
    let ended = tx
        .execute(
            "UPDATE agent_runtime.warm_sandboxes SET ended_at = now(), reason = $3
             WHERE project_id = $1::text::uuid AND id::text = $2 AND ended_at IS NULL",
            &[&project_id, &id, &why],
        )
        .await?;
    if ended == 0 {
        return Ok(false);
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "sandbox.ended".into(),
            target_kind: "warm_sandbox".into(),
            target_id: id.into(),
            data: audit::data(&json!({ "reason": why })),
        },
    )
    .await?;
    Ok(true)
}

/// Ends one warm sandbox for a person or an application (RFC 0069
/// section 7). One that is not warm is not found; one serving a run is
/// ended once the run is done, since its session is the run's.
pub async fn end_by(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
) -> Result<(), Error> {
    let busy = tx
        .query_opt(
            "SELECT busy FROM agent_runtime.warm_sandboxes
             WHERE project_id = $1::text::uuid AND id::text = $2 AND ended_at IS NULL FOR UPDATE",
            &[&project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound("warm sandbox".into()))?
        .get::<_, bool>(0);
    if busy {
        return Err(Error::Conflict(
            "a run is going in this sandbox: stop the run to end it".into(),
        ));
    }
    end(tx, actor, project_id, id, reason::PERSON).await?;
    Ok(())
}

/// Ends every warm sandbox of a project, busy or not: the kill switch.
/// A busy one's session goes with its run.
pub async fn end_all(tx: &Transaction<'_>, actor: &Actor, project_id: &str) -> Result<(), Error> {
    let rows = tx
        .query(
            "SELECT id::text FROM agent_runtime.warm_sandboxes
             WHERE project_id = $1::text::uuid AND ended_at IS NULL",
            &[&project_id],
        )
        .await?;
    for r in rows {
        end(tx, actor, project_id, r.get(0), reason::KILL).await?;
    }
    Ok(())
}

/// Ends the warm sandbox a run had taken when the run did not leave it
/// warm: its turn did not complete, or the sandbox could not take it.
/// Its session ended with the run, so agent-workspace needs no word.
pub async fn release(tx: &Transaction<'_>, run: &Run, why: &str) -> Result<(), Error> {
    let rows = tx
        .query(
            "UPDATE agent_runtime.warm_sandboxes SET told = $3
             WHERE project_id = $1::text::uuid AND last_run_id::text = $2 AND busy AND ended_at IS NULL
             RETURNING id::text",
            &[&run.project_id, &run.id, &(why == reason::FAILED)],
        )
        .await?;
    for r in rows {
        let id: String = r.get(0);
        tx.execute(
            "UPDATE agent_runtime.warm_sandboxes SET busy = false WHERE id::text = $1",
            &[&id],
        )
        .await?;
        end(tx, &system(), &run.project_id, &id, why).await?;
    }
    Ok(())
}

/// Ends the warm sandboxes whose time is up, whose agent's settings
/// changed or which were retired, and, while the machine is short of
/// memory, the oldest one (RFC 0069 section 5). Answers how many ended.
pub async fn expire(pool: &Pool) -> Result<usize, Error> {
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let rows = tx
        .query(
            "SELECT w.id::text, w.project_id::text,
                    CASE WHEN w.life_ends_at <= now() THEN $1::text
                         WHEN w.idle_until <= now() THEN $2::text
                         ELSE $3::text END
             FROM agent_runtime.warm_sandboxes w
             JOIN agent_runtime.members m ON m.id = w.member_id
             WHERE w.ended_at IS NULL AND NOT w.busy
               AND (least(w.idle_until, w.life_ends_at) <= now() OR m.status = 'retired'
                    OR w.revision <> (SELECT max(revision) FROM agent_runtime.agent_revisions a
                                      WHERE a.member_id = w.member_id))
             ORDER BY w.created_at",
            &[&reason::LIFE, &reason::QUIET, &reason::SETTINGS],
        )
        .await?;
    let mut n = 0;
    for r in &rows {
        let (id, project, why): (String, String, String) = (r.get(0), r.get(1), r.get(2));
        if end(&tx, &system(), &project, &id, &why).await? {
            n += 1;
        }
    }
    if crate::limits::memory_short() {
        let oldest = tx
            .query_opt(
                "SELECT id::text, project_id::text FROM agent_runtime.warm_sandboxes
                 WHERE ended_at IS NULL AND NOT busy ORDER BY created_at LIMIT 1",
                &[],
            )
            .await?;
        if let Some(r) = oldest {
            let (id, project): (String, String) = (r.get(0), r.get(1));
            if end(&tx, &system(), &project, &id, reason::ROOM).await? {
                n += 1;
            }
        }
    }
    tx.commit().await?;
    Ok(n)
}

/// Makes room on a host for a run placed there: when the runs going on it
/// and its warm sandboxes reach `places`, the oldest idle one is ended.
pub async fn make_room(tx: &Transaction<'_>, host: &str, places: usize) -> Result<(), Error> {
    let row = tx
        .query_one(
            "SELECT (SELECT count(*) FROM agent_runtime.runs
                     WHERE host = $1 AND status = 'running' AND session_id IS NOT NULL),
                    (SELECT count(*) FROM agent_runtime.warm_sandboxes
                     WHERE host = $1 AND ended_at IS NULL AND NOT busy)",
            &[&host],
        )
        .await?;
    let (going, warm): (i64, i64) = (row.get(0), row.get(1));
    let over = (going + warm + 1) as usize;
    if warm == 0 || over <= places {
        return Ok(());
    }
    let rows = tx
        .query(
            "SELECT id::text, project_id::text FROM agent_runtime.warm_sandboxes
             WHERE host = $1 AND ended_at IS NULL AND NOT busy ORDER BY created_at LIMIT $2",
            &[&host, &((over - places) as i64)],
        )
        .await?;
    for r in rows {
        let (id, project): (String, String) = (r.get(0), r.get(1));
        end(tx, &system(), &project, &id, reason::ROOM).await?;
    }
    Ok(())
}

/// Ends the warm sandboxes on a host about to be deleted, which need no
/// word to agent-workspace: the host goes with them.
pub async fn end_on_host(tx: &Transaction<'_>, host: &str) -> Result<(), Error> {
    let rows = tx
        .query(
            "UPDATE agent_runtime.warm_sandboxes SET told = true
             WHERE host = $1 AND ended_at IS NULL RETURNING id::text, project_id::text",
            &[&host],
        )
        .await?;
    for r in rows {
        let (id, project): (String, String) = (r.get(0), r.get(1));
        end(tx, &system(), &project, &id, reason::ROOM).await?;
    }
    Ok(())
}

/// Tells agent-workspace of each warm sandbox ended since it was last
/// told, so their sessions end and their sandboxes go. A session that has
/// ended already, or a host that no longer knows it, is told enough; a
/// host that does not answer is asked again, for an hour.
pub async fn tell_ended(pool: &Pool, keys: &KeyLookup) -> Result<(), Error> {
    let rows = {
        let conn = pool.get().await?;
        conn.query(
            "SELECT w.id::text, w.session_id, w.host, r.profile_id::text, w.ended_at < now() - interval '1 hour'
             FROM agent_runtime.warm_sandboxes w JOIN agent_runtime.runs r ON r.id = w.last_run_id
             WHERE w.ended_at IS NOT NULL AND NOT w.told AND NOT w.busy",
            &[],
        )
        .await?
    };
    for r in rows {
        let (id, session, host, profile, stale): (String, String, String, Option<String>, bool) =
            (r.get(0), r.get(1), r.get(2), r.get(3), r.get(4));
        let told = match profile {
            None => true,
            Some(profile) => {
                let profile = profiles::Store::new(pool.clone()).get(&profile).await?;
                match profiles::client_at(&profile, &host, keys) {
                    Ok(client) => match client.end_session(&session).await {
                        Ok(()) => true,
                        // Ended already, or not known there.
                        Err(e) if e.is_not_found() || e.code() == Some("conflict") => true,
                        Err(e) => {
                            eprintln!("fella-server: ending warm sandbox {id}: {e}");
                            stale
                        }
                    },
                    Err(_) => true,
                }
            }
        };
        if told {
            let conn = pool.get().await?;
            conn.execute(
                "UPDATE agent_runtime.warm_sandboxes SET told = true WHERE id::text = $1",
                &[&id],
            )
            .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(labels: &[&str], lane: Option<&str>) -> Run {
        Run {
            labels: labels.iter().map(|l| l.to_string()).collect(),
            lane: lane.map(String::from),
            harness: Some("pi".into()),
            ..Default::default()
        }
    }

    #[test]
    fn a_conversation_is_kept_warm_by_default_and_a_tree_when_chosen() {
        let mut s = agents::Settings::default();
        let chat = run(&["thread:chat-7"], Some("chat:7"));
        let task = run(&["story:1"], Some("story:1"));
        assert_eq!(thread_of(&s, &chat).as_deref(), Some("thread:chat-7"));
        assert_eq!(thread_of(&s, &task), None);
        s.warm_for = Some(vec!["trees".into()]);
        assert_eq!(thread_of(&s, &chat).as_deref(), Some("lane:chat:7"));
        assert_eq!(thread_of(&s, &task).as_deref(), Some("lane:story:1"));
        s.warm_for = Some(vec!["conversations".into(), "trees".into()]);
        assert_eq!(thread_of(&s, &chat).as_deref(), Some("thread:chat-7"));
        s.warm = Some(0);
        assert_eq!(thread_of(&s, &chat), None);
        s.warm = None;
        let talk = Run {
            harness: Some("talk".into()),
            ..chat.clone()
        };
        assert_eq!(thread_of(&s, &talk), None);
    }

    #[test]
    fn a_run_fits_only_with_the_same_tools_and_skills() {
        let a = run(&[], None);
        let b = Run {
            tools: Some(vec!["web.search".into()]),
            ..a.clone()
        };
        assert_ne!(fit(&a), fit(&b));
        assert_eq!(fit(&a), fit(&a.clone()));
    }
}
