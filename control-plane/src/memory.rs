//! Agents' memory, through agent-lore: what an agent keeps between runs,
//! outside its sandbox.
//!
//! - When a run's session starts, it is given a **pack**: the few records
//!   that best fit its task, within the project's budget of tokens, put in
//!   the prompt between the agent's instructions and its task, and logged
//!   against the run.
//! - When a run that started ends, its **episode** is written in the
//!   transaction that ends it: the task, the outcome and what the agent
//!   said, with no model asked.
//! - During a run, the agent writes, searches and forgets its own notes
//!   with the library tools `memory_remember`, `memory_recall` and
//!   `memory_forget`.
//! - The application writes records too, such as a lesson from a review,
//!   labelled as it decides; people read an agent's memory, mark a record
//!   trusted or untrusted, forget it, and share it with the agent's group or
//!   the whole project. Every change is audited, never with its text.
//! - Each day every scope is tidied with agent-lore's default policy.
//!
//! An agent writes only its own scope, `agent:<member id>`, and reads its
//! own, its group's and every group's above it (`group:<group id>`), then
//! the project's (`project:<project id>`). The server labels every record,
//! never the agent: a note a run writes after it read from outside, or
//! after a pack that held an untrusted record, is untrusted; its episode
//! is untrusted only when it read from outside.

use agent_lore::{
    Filter, Kind, Lore, PackLog, PackRequest, PgStore, PgTx, Policy, Record, Remembered, Scope,
    Trust, Version, Write,
};
use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::gateway;
use crate::org;
use crate::runs::Run;

/// The most tokens of memory a project may give each run.
pub const MAX_TOKENS: i32 = 4000;

/// The most notes one run may write with `memory_remember`, so a run that
/// loops cannot flood its agent's memory.
pub const MAX_NOTES_PER_RUN: i64 = 5;

/// The most notes one recall gives an agent.
pub const MAX_RECALL: usize = 20;

/// How many records a person or an application is shown at a time.
pub const PAGE: usize = 50;

/// The label that names a run's thread: a run labelled `thread:ticket-42`
/// is given that thread's recent episodes first, and its own episode joins
/// the thread.
pub const THREAD_LABEL: &str = "thread:";

/// Who forgets what tidying forgets.
pub fn tidier() -> Actor {
    Actor {
        kind: "system".into(),
        id: "memory-tidy".into(),
    }
}

/// An agent's own memory.
pub fn agent_scope(member_id: &str) -> Result<Scope, Error> {
    Scope::new(&format!("agent:{member_id}")).map_err(lore_error)
}

/// A group's shared memory, read by every agent in the group and in the
/// groups under it. Records reach it only by being shared.
pub fn group_scope(group_id: &str) -> Result<Scope, Error> {
    Scope::new(&format!("group:{group_id}")).map_err(lore_error)
}

/// A project's shared memory, read by every one of its agents.
pub fn project_scope(project_id: &str) -> Result<Scope, Error> {
    Scope::new(&format!("project:{project_id}")).map_err(lore_error)
}

/// What an agent's runs read: its own memory, its group's and each group's
/// above it, nearest first, then the project's. agent-lore prefers the
/// earlier scope at equal merit, so an agent's own lesson wins over its
/// group's.
pub async fn reads<C: GenericClient>(
    c: &C,
    project_id: &str,
    member_id: &str,
) -> Result<Vec<Scope>, Error> {
    let member = org::member(c, project_id, member_id).await?;
    let groups = org::groups(c, project_id).await?;
    let mut scopes = vec![agent_scope(member_id)?];
    let mut at = member.place.group_id;
    // Bounded by the number of groups, in case the tree ever had a loop.
    for _ in 0..=groups.len() {
        let Some(g) = at else { break };
        scopes.push(group_scope(&g)?);
        at = groups
            .iter()
            .find(|x| x.id == g)
            .and_then(|x| x.input.parent_id.clone());
    }
    scopes.push(project_scope(project_id)?);
    Ok(scopes)
}

/// A project's shared scopes: the project's, then each group's.
async fn shared_scopes<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Scope>, Error> {
    let mut scopes = vec![project_scope(project_id)?];
    for g in org::groups(c, project_id).await? {
        scopes.push(group_scope(&g.id)?);
    }
    Ok(scopes)
}

/// Every scope a pack of this agent's may have been drawn from: its own
/// and every shared one, so a pack built before the agent moved group is
/// still found.
async fn every_scope_of<C: GenericClient>(
    c: &C,
    project_id: &str,
    member_id: &str,
) -> Result<Vec<Scope>, Error> {
    let mut scopes = vec![agent_scope(member_id)?];
    scopes.extend(shared_scopes(c, project_id).await?);
    Ok(scopes)
}

/// The thread a run belongs to, from its `thread:` label.
pub fn thread_of(run: &Run) -> Option<String> {
    run.labels
        .iter()
        .find_map(|l| l.strip_prefix(THREAD_LABEL))
        .filter(|t| !t.is_empty())
        .map(str::to_string)
}

/// agent-lore's error as the server's: a database failure stays one, and a
/// refusal says why without agent-lore's name, as an agent or a person
/// reads it.
pub fn lore_error(e: agent_lore::Error) -> Error {
    match e {
        agent_lore::Error::Postgres(e) => Error::Database(e),
        agent_lore::Error::Pool(e) => Error::Pool(e),
        agent_lore::Error::Schema(e) => Error::Schema(format!("agents' memory: {e}")),
        agent_lore::Error::NotFound => Error::NotFound("memory record".into()),
        other => {
            let text = other.to_string();
            let why = text.strip_prefix("agent-lore: ").unwrap_or(&text);
            Error::Invalid(why.to_string())
        }
    }
}

/// A record as the API shows it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RecordView {
    pub id: i64,
    pub scope: String,
    /// `fact`, `lesson`, `preference` or `episode`.
    pub kind: String,
    pub text: String,
    pub thread: Option<String>,
    /// `trusted` or `untrusted`.
    pub trust: String,
    /// Where it came from, such as the run that wrote it.
    pub source: Option<String>,
    pub version: i32,
    pub replaced_by: Option<i64>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub last_used_at: Option<DateTime<Utc>>,
    /// How many times it was recalled or packed for a run.
    pub uses: i32,
    pub promoted_from: Option<i64>,
    pub promoted_by: Option<String>,
}

impl From<Record> for RecordView {
    fn from(r: Record) -> RecordView {
        RecordView {
            id: r.id,
            scope: r.scope.as_str().to_string(),
            kind: r.kind.as_str().to_string(),
            text: r.text,
            thread: r.thread,
            trust: r.trust.as_str().to_string(),
            source: r.source,
            version: r.version,
            replaced_by: r.replaced_by,
            created_at: r.created_at.into(),
            updated_at: r.updated_at.into(),
            last_used_at: r.last_used_at.map(DateTime::<Utc>::from),
            uses: r.uses,
            promoted_from: r.promoted_from,
            promoted_by: r.promoted_by,
        }
    }
}

/// One version of a record: its text then, or none once forgotten.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct VersionView {
    pub version: i32,
    pub text: Option<String>,
    pub trust: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub written_at: DateTime<Utc>,
    pub written_by: Option<String>,
}

impl From<Version> for VersionView {
    fn from(v: Version) -> VersionView {
        VersionView {
            version: v.version,
            text: v.text,
            trust: v.trust.as_str().to_string(),
            written_at: v.written_at.into(),
            written_by: v.written_by,
        }
    }
}

/// A record with its versions, oldest first, and what other agents of the
/// project noted alike, to suggest sharing it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct RecordDetail {
    pub record: RecordView,
    pub versions: Vec<VersionView>,
    pub similar: Vec<RecordView>,
}

/// What a run was given: the pack's size, whether it held an untrusted
/// record, its text built again from the log, and each record at the
/// version shown.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Given {
    pub tokens: i32,
    pub untrusted: bool,
    pub text: String,
    pub records: Vec<GivenRecord>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct GivenRecord {
    /// `thread` or `relevant`.
    pub part: String,
    pub record_id: i64,
    pub version: i32,
    pub kind: String,
    pub trust: String,
    /// `None` once the record was forgotten.
    pub text: Option<String>,
}

impl From<PackLog> for Given {
    fn from(log: PackLog) -> Given {
        Given {
            tokens: log.tokens,
            untrusted: log.untrusted,
            text: log.text(),
            records: log
                .entries
                .into_iter()
                .map(|e| GivenRecord {
                    part: e.part.as_str().to_string(),
                    record_id: e.record_id,
                    version: e.version,
                    kind: e.kind.as_str().to_string(),
                    trust: e.trust.as_str().to_string(),
                    text: e.text,
                })
                .collect(),
        }
    }
}

/// The tokens of memory each run of the project is given.
pub async fn tokens<C: GenericClient>(c: &C, project_id: &str) -> Result<i32, Error> {
    let row = c
        .query_opt(
            "SELECT memory_tokens FROM agent_runtime.projects WHERE id::text = $1",
            &[&project_id],
        )
        .await?
        .ok_or_else(|| Error::NotFound("project".into()))?;
    Ok(row.get(0))
}

/// Sets the tokens of memory each run is given, 0 for none, recorded as
/// `memory.tokens_set`.
pub async fn set_tokens(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    tokens: i32,
) -> Result<i32, Error> {
    if !(0..=MAX_TOKENS).contains(&tokens) {
        return Err(Error::Invalid(format!(
            "memory's tokens are 0 to {MAX_TOKENS}"
        )));
    }
    tx.execute(
        "UPDATE agent_runtime.projects SET memory_tokens = $2 WHERE id::text = $1",
        &[&project_id, &tokens],
    )
    .await?;
    record(
        tx,
        project_id,
        actor,
        "memory.tokens_set",
        "project",
        project_id,
        json!({ "tokens": tokens }),
    )
    .await?;
    Ok(tokens)
}

/// The memory text for a run's prompt, built when its session starts and
/// logged against the run: empty when the project gives none or the agent
/// has none yet. Starting the session again, after a crash, gives the
/// same text from the log rather than a second pack.
///
/// `with_thread` false leaves the thread's recent episodes out: the run is
/// given its conversation itself instead (RFC 0014).
pub async fn pack(pool: &Pool, run: &Run, with_thread: bool) -> Result<String, Error> {
    let (built, budget, scopes, files) = {
        let conn = pool.get().await?;
        if is_off(&**conn, run).await? {
            return Ok(String::new());
        }
        let built: Option<i32> = conn
            .query_one(
                "SELECT memory_tokens FROM agent_runtime.runs WHERE id::text = $1",
                &[&run.id],
            )
            .await?
            .get(0);
        let budget = tokens(&**conn, &run.project_id).await?;
        let scopes = reads(&**conn, &run.project_id, &run.agent_id).await?;
        let files = crate::notes::has_store(&**conn, &run.project_id).await?;
        (built, budget, scopes, files)
    };
    let lore = Lore::new(PgStore::new(pool.clone()));
    if built.is_some() {
        let mut logs = lore.pack_of(&scopes, &run.id).await.map_err(lore_error)?;
        return Ok(logs.pop().map(|l| l.text()).unwrap_or_default());
    }
    let (text, used, untrusted) = if budget > 0 {
        let request = PackRequest {
            thread: thread_of(run).filter(|_| with_thread),
            budget: budget as usize,
            // A private run's pack is not logged: it leaves nothing behind.
            run: (!is_private(run)).then(|| run.id.clone()),
            // Its own notes are files, listed in the prompt (RFC 0034):
            // what its group and project share is still recalled.
            relevant_from: files.then(|| {
                let own = agent_scope(&run.agent_id).ok();
                scopes
                    .iter()
                    .filter(|s| Some(*s) != own.as_ref())
                    .cloned()
                    .collect()
            }),
            ..PackRequest::new(&run.task)
        };
        let pack = lore.pack(&scopes, &request).await.map_err(lore_error)?;
        (pack.text, pack.tokens as i32, pack.untrusted)
    } else {
        (String::new(), 0, false)
    };
    // Only ever raised: a run marked before its pack, for an answer or a
    // file of outside content it was given, stays marked.
    let conn = pool.get().await?;
    conn.execute(
        "UPDATE agent_runtime.runs SET memory_tokens = $2,
             memory_untrusted = memory_untrusted OR $3 WHERE id::text = $1",
        &[&run.id, &used, &untrusted],
    )
    .await?;
    Ok(text)
}

/// What a run was given, if a pack was logged for it.
pub async fn given<C: GenericClient>(
    c: &C,
    pool: &Pool,
    run: &Run,
) -> Result<Option<Given>, Error> {
    let scopes = every_scope_of(c, &run.project_id, &run.agent_id).await?;
    let mut logs = Lore::new(PgStore::new(pool.clone()))
        .pack_of(&scopes, &run.id)
        .await
        .map_err(lore_error)?;
    Ok(logs.pop().map(Given::from))
}

/// The label of a private run (RFC 0034 step 3): it may read memory but
/// leaves nothing in it.
pub const PRIVATE_LABEL: &str = "private";

/// Whether `run` is private: nothing from it is kept in memory.
pub fn is_private(run: &Run) -> bool {
    run.labels.iter().any(|l| l == PRIVATE_LABEL)
}

/// Whether `run`'s agent had its memory switched off at the run's
/// revision: nothing is kept between its runs.
pub async fn is_off<C: GenericClient>(c: &C, run: &Run) -> Result<bool, Error> {
    let row = c
        .query_opt(
            "SELECT settings->>'memory' FROM agent_runtime.agent_revisions
             WHERE member_id::text = $1 AND revision = $2",
            &[&run.agent_id, &run.revision],
        )
        .await?;
    Ok(row.and_then(|r| r.get::<_, Option<String>>(0)).as_deref() == Some("off"))
}

/// The tools a run whose agent's memory is off may not call.
const MEMORY_TOOLS: &[&str] = &[
    "memory_remember",
    "memory_recall",
    "memory_forget",
    "note_save",
];

/// The tools that keep something for later runs, which a private run may
/// not call, even to propose.
const KEEPING_TOOLS: &[&str] = &[
    "memory_remember",
    "memory_forget",
    "note_save",
    "core_notes_set",
    "project_notes_set",
];

/// Why `run` may not call the memory tool `name`, if it may not: its
/// agent's memory is off, or the run is private.
pub async fn refusal<C: GenericClient>(
    c: &C,
    run: &Run,
    name: &str,
) -> Result<Option<String>, Error> {
    if is_private(run) && KEEPING_TOOLS.contains(&name) {
        return Ok(Some(
            "this conversation is private: nothing from it is kept for later runs".into(),
        ));
    }
    if MEMORY_TOOLS.contains(&name) && is_off(c, run).await? {
        return Ok(Some(
            "your memory is switched off: nothing is kept between your runs".into(),
        ));
    }
    Ok(None)
}

/// Whether a note a run writes now is untrusted: its pack held an
/// untrusted record, or it has read from outside.
pub async fn tainted<C: GenericClient>(c: &C, run: &Run) -> Result<bool, Error> {
    let untrusted: bool = c
        .query_one(
            "SELECT memory_untrusted FROM agent_runtime.runs WHERE id::text = $1",
            &[&run.id],
        )
        .await?
        .get(0);
    Ok(untrusted || read_outside(c, run).await?)
}

/// Whether a run has read from outside: a call of a tool marked `outside`
/// that ran and answered, or of one that gave back text kept from outside.
pub async fn read_outside<C: GenericClient>(c: &C, run: &Run) -> Result<bool, Error> {
    let given = gateway::tools_of(c, run).await?;
    let history = gateway::history(c, &run.id).await?;
    let kept = history.iter().any(|call| {
        given
            .iter()
            .any(|t| t.kind == "library" && t.name == call.tool)
            && call
                .result
                .as_ref()
                .is_some_and(gateway::holds_untrusted_text)
    });
    Ok(kept
        || gateway::read_outside(&history, &given)
        || gateway::carried_outside(c, &run.id).await?)
}

/// Marks a run as given untrusted content: what it keeps is untrusted, and
/// it sends only through a person (RFC 0050).
pub async fn mark_untrusted<C: GenericClient>(c: &C, run_id: &str) -> Result<(), Error> {
    c.execute(
        "UPDATE agent_runtime.runs SET memory_untrusted = true WHERE id::text = $1",
        &[&run_id],
    )
    .await?;
    Ok(())
}

/// The same for a run whose task itself may hold it, as another agent wrote
/// it: an address in the task is then not a person's to open.
pub async fn mark_task_outside<C: GenericClient>(c: &C, run_id: &str) -> Result<(), Error> {
    c.execute(
        "UPDATE agent_runtime.runs SET memory_untrusted = true, task_outside = true
         WHERE id::text = $1",
        &[&run_id],
    )
    .await?;
    Ok(())
}

/// Whether a run's task or brief may hold what another run read from
/// outside: its parent's, or an earlier run's of the same brief.
pub async fn passed_on<C: GenericClient>(c: &C, run: &Run) -> Result<bool, Error> {
    if let Some(parent) = &run.parent_run_id {
        let parent = crate::runs::get(c, &run.project_id, parent).await?;
        if tainted(c, &parent).await? {
            return Ok(true);
        }
    }
    if let Some(brief) = crate::briefs::brief_of(run) {
        let label = crate::briefs::label(brief);
        let runs = crate::runs::list(c, &run.project_id, None, Some(&label), None, 500).await?;
        for other in runs.iter().filter(|r| r.id != run.id) {
            if tainted(c, other).await? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn trust_of(tainted: bool) -> Trust {
    if tainted {
        Trust::Untrusted
    } else {
        Trust::Trusted
    }
}

/// Writes the episode of a run that has just ended, in the transaction
/// that ends it, so it is kept if and only if the end is. A run that
/// never started a session did nothing and leaves none. Memory never stops
/// a run from ending: a write agent-lore refuses is rolled back alone and
/// reported.
///
/// An episode is untrusted only when the run read from outside, not when
/// its pack held an untrusted record: the server writes it from the run's
/// task and outcome, and that record keeps its own label, so one untrusted
/// record does not make every later episode untrusted.
pub async fn episode(tx: &Transaction<'_>, run: &Run) -> Result<(), Error> {
    if run.session_id.is_none()
        || is_private(run)
        || crate::memory_pass::is_pass(run)
        || crate::conversation::is_save(run)
        || crate::rooms::is_summary(run)
        || is_off(tx, run).await?
    {
        return Ok(());
    }
    let said = [&run.answer, &run.reason]
        .into_iter()
        .find(|s| !s.trim().is_empty())
        .cloned()
        .unwrap_or_default();
    let write = Write {
        thread: thread_of(run),
        trust: trust_of(read_outside(tx, run).await?),
        source: Some(format!("run:{}", run.id)),
        ..Write::new(
            Kind::Episode,
            episode_text(&run.task, run.outcome.as_deref().unwrap_or(""), &said),
        )
    };
    let scope = agent_scope(&run.agent_id)?;
    // A savepoint, so a refused write aborts only itself: Postgres aborts
    // the whole transaction on an error otherwise.
    tx.batch_execute("SAVEPOINT memory_episode").await?;
    match Lore::new(PgTx::new(tx)).remember(&scope, write).await {
        Ok(_) => tx.batch_execute("RELEASE SAVEPOINT memory_episode").await?,
        Err(e) => {
            eprintln!("fella-server: memory: the episode of run {}: {e}", run.id);
            tx.batch_execute("ROLLBACK TO SAVEPOINT memory_episode")
                .await?;
        }
    }
    Ok(())
}

/// An episode in a sentence or three: the task's first line, how the run
/// ended, and what the agent said, within agent-lore's limit.
fn episode_text(task: &str, outcome: &str, said: &str) -> String {
    let first = task
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let first = if first.chars().count() > 160 {
        let kept: String = first.chars().take(159).collect();
        format!("{kept}…")
    } else {
        first.to_string()
    };
    let outcome = if outcome.is_empty() { "ended" } else { outcome };
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = if said.is_empty() {
        format!("Task: {first} Outcome: {outcome}.")
    } else {
        format!("Task: {first} Outcome: {outcome}. {said}")
    };
    cut(&text)
}

/// `text` within agent-lore's limit, cut with an ellipsis when longer.
fn cut(text: &str) -> String {
    if text.chars().count() <= agent_lore::MAX_TEXT {
        return text.to_string();
    }
    let kept: String = text.chars().take(agent_lore::MAX_TEXT - 1).collect();
    format!("{kept}…")
}

// The library tools an agent uses in a run.

#[derive(Deserialize)]
struct Note {
    kind: String,
    text: String,
    #[serde(default)]
    replaces: Option<i64>,
}

#[derive(Deserialize)]
struct Query {
    query: String,
    #[serde(default)]
    limit: Option<usize>,
}

#[derive(Deserialize)]
struct Forget {
    id: i64,
}

/// A refusal the agent reads, or the database failing.
type ToolAnswer = Result<Result<Value, String>, Error>;

/// A lore refusal as the agent's answer; only the database failing stays
/// an error.
fn refused(e: agent_lore::Error) -> ToolAnswer {
    match lore_error(e) {
        Error::Invalid(why) => Ok(Err(why)),
        Error::NotFound(_) => Ok(Err("there is no such note in your memory".into())),
        other => Err(other),
    }
}

/// `memory_remember`: a note in the agent's own memory, labelled by the
/// server, at most [`MAX_NOTES_PER_RUN`] a run.
pub async fn remember(
    pool: &Pool,
    broker: &crate::broker::Client,
    run: &Run,
    arguments: &Value,
) -> ToolAnswer {
    let note: Note = match serde_json::from_value(arguments.clone()) {
        Ok(n) => n,
        Err(e) => return Ok(Err(format!("memory_remember's arguments: {e}"))),
    };
    let kind = match Kind::parse(&note.kind) {
        Some(Kind::Episode) | None => {
            return Ok(Err(
                "a note's kind is fact, lesson or preference; episodes are written by the server"
                    .into(),
            ));
        }
        Some(k) => k,
    };
    let (written, tainted) = {
        let conn = pool.get().await?;
        let written: i64 = conn
            .query_one(
                "SELECT count(*) FROM agent_runtime.tool_calls
                 WHERE run_id::text = $1 AND tool = 'memory_remember'
                   AND refused_by IS NULL AND result IS NOT NULL",
                &[&run.id],
            )
            .await?
            .get(0);
        (written, tainted(&**conn, run).await?)
    };
    if written >= MAX_NOTES_PER_RUN {
        return Ok(Err(format!(
            "a run writes at most {MAX_NOTES_PER_RUN} notes; keep the ones that matter most"
        )));
    }
    // Notes are files once the project keeps files (RFC 0034 step 2).
    let folder = {
        let conn = pool.get().await?;
        crate::notes::folder(&**conn, &run.project_id, &run.agent_id).await?
    };
    if let Some(folder) = folder {
        if note.replaces.is_some() {
            return Ok(Err(
                "your notes are files now: change one with note_save, the whole file".into(),
            ));
        }
        return crate::notes::remember(pool, broker, run, &folder, kind, &note.text, tainted).await;
    }
    let write = Write {
        trust: trust_of(tainted),
        source: Some(format!("run:{}", run.id)),
        replaces: note.replaces,
        ..Write::new(kind, note.text)
    };
    let lore = Lore::new(PgStore::new(pool.clone()));
    match lore.remember(&agent_scope(&run.agent_id)?, write).await {
        Ok(Remembered { record, created }) => Ok(Ok(json!({
            "id": record.id,
            "created": created,
            "trust": record.trust.as_str(),
        }))),
        Err(e) => refused(e),
    }
}

/// `memory_recall`: the notes that best match a query, from the agent's
/// own memory and the shared ones it reads.
pub async fn recall(pool: &Pool, run: &Run, arguments: &Value) -> ToolAnswer {
    let q: Query = match serde_json::from_value(arguments.clone()) {
        Ok(q) => q,
        Err(e) => return Ok(Err(format!("memory_recall's arguments: {e}"))),
    };
    let scopes = {
        let conn = pool.get().await?;
        reads(&**conn, &run.project_id, &run.agent_id).await?
    };
    let limit = q.limit.unwrap_or(5).clamp(1, MAX_RECALL);
    let lore = Lore::new(PgStore::new(pool.clone()));
    match lore.recall(&scopes, &q.query, limit).await {
        Ok(found) => {
            let notes: Vec<Value> = found
                .into_iter()
                .map(|r| {
                    json!({
                        "id": r.id,
                        "kind": r.kind.as_str(),
                        "text": r.text,
                        "trust": r.trust.as_str(),
                        "shared": r.scope != scopes[0],
                    })
                })
                .collect();
            Ok(Ok(json!({ "notes": notes })))
        }
        Err(e) => refused(e),
    }
}

/// `memory_forget`: forgets one of the agent's own notes, naming the run.
pub async fn forget(pool: &Pool, run: &Run, arguments: &Value) -> ToolAnswer {
    let f: Forget = match serde_json::from_value(arguments.clone()) {
        Ok(f) => f,
        Err(e) => return Ok(Err(format!("memory_forget's arguments: {e}"))),
    };
    let by = format!("run:{}", run.id);
    let lore = Lore::new(PgStore::new(pool.clone()));
    match lore
        .forget(&agent_scope(&run.agent_id)?, f.id, Some(&by))
        .await
    {
        Ok(()) => Ok(Ok(json!({ "id": f.id, "forgotten": true }))),
        Err(e) => refused(e),
    }
}

// What people and applications do with an agent's memory.

/// What to list of an agent's memory.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Listing {
    /// Words to search for; otherwise the newest first.
    #[serde(default)]
    pub q: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    /// Only records older than this id, for the next page of a listing.
    #[serde(default)]
    pub before: Option<i64>,
}

fn kind_named(name: &str) -> Result<Kind, Error> {
    Kind::parse(name).ok_or_else(|| {
        Error::Invalid("a record's kind is fact, lesson, preference or episode".into())
    })
}

fn trust_named(name: &str) -> Result<Trust, Error> {
    Trust::parse(name)
        .ok_or_else(|| Error::Invalid("a record's trust is trusted or untrusted".into()))
}

/// The agent's own scope, once it is known to be an agent of the project.
async fn agent_of<C: GenericClient>(
    c: &C,
    project_id: &str,
    member_id: &str,
) -> Result<Scope, Error> {
    let member = org::member(c, project_id, member_id).await?;
    if member.kind != "agent" {
        return Err(Error::NotFound("agent".into()));
    }
    agent_scope(member_id)
}

/// An agent's own records, a page at a time: those matching `q`, best
/// first, or the newest first. Reading counts no use, so a person looking
/// changes nothing the agent is given.
pub async fn records<C: GenericClient>(
    c: &C,
    pool: &Pool,
    project_id: &str,
    member_id: &str,
    listing: &Listing,
) -> Result<Vec<RecordView>, Error> {
    let scope = agent_of(c, project_id, member_id).await?;
    let kind = listing.kind.as_deref().map(kind_named).transpose()?;
    let scopes = [scope];
    let lore = Lore::new(PgStore::new(pool.clone()));
    let found = match listing
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
    {
        Some(q) => lore
            .find(&scopes, q, agent_lore::MAX_LIMIT)
            .await
            .map_err(lore_error)?
            .into_iter()
            .filter(|r| kind.is_none_or(|k| r.kind == k))
            .filter(|r| listing.before.is_none_or(|b| r.id < b))
            .take(PAGE)
            .collect(),
        None => {
            let filter = Filter {
                kinds: kind.into_iter().collect(),
                before: listing.before,
                limit: PAGE,
                ..Filter::default()
            };
            lore.list(&scopes, &filter).await.map_err(lore_error)?
        }
    };
    Ok(found.into_iter().map(RecordView::from).collect())
}

/// One of an agent's records with its versions, and the similar notes of
/// the project's other agents.
pub async fn record_detail<C: GenericClient>(
    c: &C,
    pool: &Pool,
    project_id: &str,
    member_id: &str,
    id: i64,
) -> Result<RecordDetail, Error> {
    let scope = agent_of(c, project_id, member_id).await?;
    let lore = Lore::new(PgStore::new(pool.clone()));
    let record = lore
        .get(std::slice::from_ref(&scope), id)
        .await
        .map_err(lore_error)?
        .ok_or_else(|| Error::NotFound("memory record".into()))?;
    let versions = lore.versions(&scope, id).await.map_err(lore_error)?;
    let mut others = Vec::new();
    for m in org::members(c, project_id).await? {
        if m.kind == "agent" && m.id != member_id {
            others.push(agent_scope(&m.id)?);
        }
    }
    let similar = lore
        .similar(&scope, id, &others, 5)
        .await
        .map_err(lore_error)?;
    Ok(RecordDetail {
        record: record.into(),
        versions: versions.into_iter().map(VersionView::from).collect(),
        similar: similar.into_iter().map(RecordView::from).collect(),
    })
}

/// A record the application writes into an agent's memory, such as a
/// lesson from a review, labelled as the application says.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewRecord {
    pub kind: String,
    pub text: String,
    pub trust: String,
    #[serde(default)]
    pub thread: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}

/// Writes a record into an agent's memory, recorded as `memory.written`
/// with its kind and label, never its text. A record saying what one
/// already says is that one, with `created: false`.
pub async fn write(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    member_id: &str,
    new: NewRecord,
) -> Result<(RecordView, bool), Error> {
    write_record(
        tx,
        actor,
        project_id,
        member_id,
        new,
        None,
        "memory.written",
    )
    .await
}

/// A record kept elsewhere before, for [`import`]: the agent it is the
/// memory of, and when it was written.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PastRecord {
    pub agent_id: String,
    pub kind: String,
    pub text: String,
    pub trust: String,
    #[serde(default)]
    pub thread: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(deserialize_with = "crate::time::deserialize")]
    pub written_at: DateTime<Utc>,
}

/// Brings a record kept elsewhere into its agent's memory, written when
/// it was, recorded as `memory.imported` without its text. Sent again, it
/// is the record already there, with `created: false`.
pub async fn import(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    past: PastRecord,
) -> Result<(RecordView, bool), Error> {
    let at = std::time::SystemTime::from(past.written_at);
    write_record(
        tx,
        actor,
        project_id,
        &past.agent_id,
        NewRecord {
            kind: past.kind,
            text: past.text,
            trust: past.trust,
            thread: past.thread,
            source: past.source,
        },
        Some(at),
        "memory.imported",
    )
    .await
}

/// The two above: a record written now, or when it was.
async fn write_record(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    member_id: &str,
    new: NewRecord,
    written_at: Option<std::time::SystemTime>,
    action: &str,
) -> Result<(RecordView, bool), Error> {
    let scope = agent_of(tx, project_id, member_id).await?;
    let write = Write {
        thread: new.thread,
        trust: trust_named(&new.trust)?,
        source: new.source,
        written_at,
        ..Write::new(kind_named(&new.kind)?, new.text)
    };
    let Remembered { record: r, created } = Lore::new(PgTx::new(tx))
        .remember(&scope, write)
        .await
        .map_err(lore_error)?;
    if created {
        record(
            tx,
            project_id,
            actor,
            action,
            "agent",
            member_id,
            json!({ "record_id": r.id, "kind": r.kind.as_str(), "trust": r.trust.as_str() }),
        )
        .await?;
    }
    Ok((r.into(), created))
}

/// Marks one of an agent's records trusted or untrusted, as a new version
/// naming who did, recorded as `memory.relabelled`.
pub async fn relabel(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    member_id: &str,
    id: i64,
    trust: &str,
) -> Result<RecordView, Error> {
    let scope = agent_of(tx, project_id, member_id).await?;
    let trust = trust_named(trust)?;
    let by = actor_name(actor);
    let r = Lore::new(PgTx::new(tx))
        .relabel(&scope, id, trust, Some(&by))
        .await
        .map_err(lore_error)?;
    record(
        tx,
        project_id,
        actor,
        "memory.relabelled",
        "agent",
        member_id,
        json!({ "record_id": id, "trust": trust.as_str() }),
    )
    .await?;
    Ok(r.into())
}

/// Forgets one of an agent's records: its text and every version's go,
/// recorded as `memory.forgotten`.
pub async fn forget_record(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    member_id: &str,
    id: i64,
) -> Result<(), Error> {
    let scope = agent_of(tx, project_id, member_id).await?;
    Lore::new(PgTx::new(tx))
        .forget(&scope, id, Some(&actor_name(actor)))
        .await
        .map_err(lore_error)?;
    record(
        tx,
        project_id,
        actor,
        "memory.forgotten",
        "agent",
        member_id,
        json!({ "record_id": id }),
    )
    .await
}

/// Where a record is shared to: the agent's own group, or the project.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ShareTo {
    Group,
    Project,
}

/// Shares one of an agent's trusted records with its group or the whole
/// project, as a trusted copy that links back to it, recorded as
/// `memory.promoted`. agent-lore refuses an untrusted record and an
/// episode.
pub async fn promote(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    member_id: &str,
    id: i64,
    to: ShareTo,
) -> Result<(RecordView, bool), Error> {
    let scope = agent_of(tx, project_id, member_id).await?;
    let target = match to {
        ShareTo::Project => project_scope(project_id)?,
        ShareTo::Group => {
            let member = org::member(tx, project_id, member_id).await?;
            let group = member.place.group_id.ok_or_else(|| {
                Error::Invalid(format!(
                    "{} is in no group; share with the project instead",
                    member.place.name
                ))
            })?;
            group_scope(&group)?
        }
    };
    let Remembered { record: r, created } = Lore::new(PgTx::new(tx))
        .promote(&scope, id, &target, Some(&actor_name(actor)))
        .await
        .map_err(lore_error)?;
    record(
        tx,
        project_id,
        actor,
        "memory.promoted",
        "agent",
        member_id,
        json!({ "record_id": id, "to": r.scope.as_str(), "shared_id": r.id }),
    )
    .await?;
    Ok((r.into(), created))
}

/// The project's shared records, newest first, or best first for `q`.
pub async fn shared<C: GenericClient>(
    c: &C,
    pool: &Pool,
    project_id: &str,
    listing: &Listing,
) -> Result<Vec<RecordView>, Error> {
    let scopes = shared_scopes(c, project_id).await?;
    let lore = Lore::new(PgStore::new(pool.clone()));
    let found = match listing
        .q
        .as_deref()
        .map(str::trim)
        .filter(|q| !q.is_empty())
    {
        Some(q) => lore.find(&scopes, q, PAGE).await,
        None => {
            let filter = Filter {
                kinds: listing
                    .kind
                    .as_deref()
                    .map(kind_named)
                    .transpose()?
                    .into_iter()
                    .collect(),
                before: listing.before,
                limit: PAGE,
                ..Filter::default()
            };
            lore.list(&scopes, &filter).await
        }
    }
    .map_err(lore_error)?;
    Ok(found.into_iter().map(RecordView::from).collect())
}

/// Forgets a shared record, recorded as `memory.forgotten`.
pub async fn forget_shared(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: i64,
) -> Result<(), Error> {
    let scopes = shared_scopes(tx, project_id).await?;
    let lore = Lore::new(PgTx::new(tx));
    let found = lore
        .get(&scopes, id)
        .await
        .map_err(lore_error)?
        .ok_or_else(|| Error::NotFound("shared memory record".into()))?;
    lore.forget(&found.scope, id, Some(&actor_name(actor)))
        .await
        .map_err(lore_error)?;
    record(
        tx,
        project_id,
        actor,
        "memory.forgotten",
        "memory",
        found.scope.as_str(),
        json!({ "record_id": id }),
    )
    .await
}

/// Tidies every scope of every project with agent-lore's default policy:
/// old episodes fade and no scope grows past its ceiling. Each project
/// that lost records has one `memory.tidied` by `system:memory-tidy`, with
/// how many. Answers how many went in all.
pub async fn tidy_all(pool: &Pool) -> Result<usize, Error> {
    let policy = Policy::default();
    let projects: Vec<String> = {
        let conn = pool.get().await?;
        conn.query("SELECT id::text FROM agent_runtime.projects", &[])
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect()
    };
    let lore = Lore::new(PgStore::new(pool.clone()));
    let by = actor_name(&tidier());
    let mut total = 0;
    for project in projects {
        let scopes = {
            let conn = pool.get().await?;
            let mut scopes = shared_scopes(&**conn, &project).await?;
            for m in org::members(&**conn, &project).await? {
                if m.kind == "agent" {
                    scopes.push(agent_scope(&m.id)?);
                }
            }
            scopes
        };
        let mut gone = 0;
        for scope in &scopes {
            gone += lore
                .tidy(scope, &policy, Some(&by))
                .await
                .map_err(lore_error)?
                .len();
        }
        if gone > 0 {
            let mut conn = pool.get().await?;
            let tx = conn.transaction().await?;
            record(
                &tx,
                &project,
                &tidier(),
                "memory.tidied",
                "project",
                &project,
                json!({ "forgotten": gone }),
            )
            .await?;
            tx.commit().await?;
        }
        total += gone;
    }
    Ok(total)
}

/// Who did a change, as agent-lore's versions name them.
fn actor_name(actor: &Actor) -> String {
    format!("{}:{}", actor.kind, actor.id)
}

async fn record(
    tx: &Transaction<'_>,
    project_id: &str,
    actor: &Actor,
    action: &str,
    kind: &str,
    id: &str,
    data: Value,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn run(labels: &[&str]) -> Run {
        Run {
            id: "r1".into(),
            agent_id: "a1".into(),
            revision: None,
            task: String::new(),
            status: "ended".into(),
            outcome: None,
            reason: String::new(),
            budget_usd: 0.0,
            model: None,
            profile_id: None,
            harness: None,
            session_id: None,
            created_at: Utc::now(),
            started_at: None,
            ended_at: None,
            project_id: "p1".into(),
            last_seq: 0,
            answer: String::new(),
            cost_usd: 0.0,
            labels: labels.iter().map(|l| l.to_string()).collect(),
            lane: None,
            admitted: true,
            waiting_for: None,
            run_minutes: None,
            parent_run_id: None,
            tree_cost_usd: 0.0,
            tools: None,
            skills: None,
            host: None,
            subagent: false,
            warm_from: None,
            session_turn: None,
        }
    }

    #[test]
    fn a_run_belongs_to_the_thread_its_label_names() {
        assert_eq!(
            thread_of(&run(&["origin:chat", "thread:ticket-42"])).as_deref(),
            Some("ticket-42")
        );
        assert_eq!(thread_of(&run(&["origin:chat"])), None);
        assert_eq!(thread_of(&run(&["thread:"])), None);
    }

    #[test]
    fn an_episode_says_the_task_the_outcome_and_what_was_said() {
        assert_eq!(
            episode_text(
                "\n  Find five leads.\nMore detail.",
                "done",
                "Found  four.\n"
            ),
            "Task: Find five leads. Outcome: done. Found four."
        );
        assert_eq!(
            episode_text("Draft a post.", "", ""),
            "Task: Draft a post. Outcome: ended."
        );
        let long = episode_text("Task", "done", &"word ".repeat(200));
        assert_eq!(long.chars().count(), agent_lore::MAX_TEXT);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn scopes_name_their_owner() {
        assert_eq!(agent_scope("a1").unwrap().as_str(), "agent:a1");
        assert_eq!(group_scope("g1").unwrap().as_str(), "group:g1");
        assert_eq!(project_scope("p1").unwrap().as_str(), "project:p1");
    }
}
