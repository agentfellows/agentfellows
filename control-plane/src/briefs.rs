//! Briefs (RFC 0025): a request a person gives a team of agents, carried by
//! one lead to a proposal.
//!
//! A person opens a brief with its lead and the members who may work on
//! it. The lead is woken first and hands out pieces with `brief_plan`;
//! each piece wakes its assignee, who hands in its result with
//! `brief_result`, which wakes the lead again. Results that arrive together
//! wake the lead once, as agent-shift merges an agent's wakes. The lead
//! may send a piece back with `brief_assign`, and ends with
//! `brief_propose`: the brief then waits for a person, who approves it or
//! returns it with a comment, which wakes the lead.
//!
//! Every wake is labelled `brief:<id>` and checked against the brief's
//! budget and its number of runs first: past either, the brief stops. A
//! person waits on a brief, so its shifts are not held by wake hours
//! ([`SOURCE`]), only by the switch for woken work and its caps.
//!
//! What happens is kept as the brief's entries, typed records the person
//! reads and each run is given ([`context`]). The audit chain records each
//! step with sizes, never text.

use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::agents::{self, Tool};
use crate::audit::{self, Actor, Entry as AuditEntry};
use crate::runs::Run;
use crate::wakes::{self, NewWake};

/// The label a brief's runs carry, `brief:<id>`.
pub const LABEL: &str = "brief:";

/// The source of a brief's wakes. A person waits on a brief, so a shift of
/// these wakes is not held by wake hours.
pub const SOURCE: &str = "brief";

/// The most members besides the lead.
pub const MAX_MEMBERS: usize = 8;

/// A brief's budget and runs when the request does not say.
pub const DEFAULT_BUDGET_USD: f64 = 2.0;
pub const DEFAULT_MAX_RUNS: i32 = 12;

/// The most pieces a brief has.
const MAX_PIECES: i64 = 20;

/// How much of a brief's history a run is given.
const CONTEXT_ENTRIES: i64 = 40;
const ONE_CHARS: usize = 3_000;

/// A brief, as a person sees it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Brief {
    pub id: String,
    pub title: String,
    pub request: String,
    pub lead: Member,
    pub members: Vec<Member>,
    /// `planning`, `working`, `waiting` (on a person: a question, or the
    /// lead is stuck), `proposed`, `done` or `stopped`.
    pub state: String,
    /// Why it stopped, when it did.
    pub stopped_reason: String,
    /// While it waits on a person: the lead's question, or why it is stuck.
    pub waiting_for: String,
    pub budget_usd: f64,
    pub max_runs: i32,
    /// What its runs have cost, and how many there were.
    pub spent_usd: f64,
    pub runs: i64,
    /// The agents working on it now, each with its run.
    pub working: Vec<Working>,
    pub pieces: Vec<Piece>,
    /// The lead's proposal while it waits, or once decided.
    pub proposal: String,
    pub created_at: String,
    pub updated_at: String,
}

/// An agent of a brief, by its id here, with its name.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Member {
    pub id: String,
    pub name: String,
}

/// An agent working on a brief now, and its run.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Working {
    pub agent_id: String,
    pub run_id: String,
}

/// One piece of a brief's plan.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Piece {
    pub number: i32,
    pub title: String,
    pub assignee: Member,
    pub done_when: String,
    /// `working`, `done` or `cannot`.
    pub state: String,
    pub result: String,
}

/// One thing that happened on a brief.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Entry {
    pub id: i64,
    /// `request`, `said`, `plan`, `assigned`, `result`, `cannot`, `asked`,
    /// `proposal`, `approved`, `returned`, `stopped` or `note`.
    pub kind: String,
    /// `person`, `agent`, `key` (an application's) or `system`, the server
    /// itself.
    pub by_kind: String,
    pub by_id: String,
    pub by_name: String,
    pub piece: Option<i32>,
    pub text: String,
    pub at: String,
}

/// What a person opens a brief with.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewBrief {
    pub title: String,
    pub request: String,
    pub lead_id: String,
    #[serde(default)]
    pub members: Vec<String>,
    #[serde(default)]
    pub budget_usd: Option<f64>,
    #[serde(default)]
    pub max_runs: Option<i32>,
}

/// The label of brief `id`'s runs.
pub fn label(id: &str) -> String {
    format!("{LABEL}{id}")
}

/// The brief a run works on, from its labels.
pub fn brief_of(run: &Run) -> Option<&str> {
    run.labels.iter().find_map(|l| l.strip_prefix(LABEL))
}

fn server() -> Actor {
    crate::sessions::system()
}

fn agent_actor(id: &str) -> Actor {
    Actor {
        kind: "agent".into(),
        id: id.into(),
    }
}

async fn name_of<C: GenericClient>(c: &C, project_id: &str, agent_id: &str) -> String {
    agents::get(c, project_id, agent_id)
        .await
        .map(|a| a.member.place.name)
        .unwrap_or_else(|_| "a former agent".into())
}

async fn member<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Member {
    Member {
        id: id.to_string(),
        name: name_of(c, project_id, id).await,
    }
}

/// Opens a brief, recorded as `brief.opened`, and wakes its lead to plan.
pub async fn open(
    pool: &Pool,
    actor: &Actor,
    project_id: &str,
    new: &NewBrief,
) -> Result<Brief, Error> {
    let title = new.title.trim();
    let request = new.request.trim();
    if title.is_empty() || title.chars().count() > 120 {
        return Err(Error::Invalid(
            "a brief's title is 1 to 120 characters".into(),
        ));
    }
    if request.is_empty() || request.chars().count() > 20_000 {
        return Err(Error::Invalid(
            "a brief's request is 1 to 20,000 characters".into(),
        ));
    }
    let budget = new.budget_usd.unwrap_or(DEFAULT_BUDGET_USD);
    if !(budget > 0.0 && budget <= 1_000.0) {
        return Err(Error::Invalid(
            "a brief's budget is more than 0 and at most 1,000 US dollars".into(),
        ));
    }
    let max_runs = new.max_runs.unwrap_or(DEFAULT_MAX_RUNS);
    if !(1..=200).contains(&max_runs) {
        return Err(Error::Invalid("a brief has 1 to 200 runs".into()));
    }
    let mut members: Vec<String> = Vec::new();
    for m in &new.members {
        if *m != new.lead_id && !members.contains(m) {
            members.push(m.clone());
        }
    }
    if members.len() > MAX_MEMBERS {
        return Err(Error::Invalid(format!(
            "a brief has at most {MAX_MEMBERS} members besides its lead"
        )));
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    for id in std::iter::once(&new.lead_id).chain(members.iter()) {
        let a = agents::get(&*tx, project_id, id).await?;
        if a.member.status != "active" {
            return Err(Error::Invalid(format!(
                "{} is {}, not active",
                a.member.place.name, a.member.status
            )));
        }
    }
    let row = tx
        .query_one(
            "INSERT INTO agent_runtime.briefs
               (project_id, title, request, lead_id, members, budget_usd, max_runs,
                opened_by_kind, opened_by_id)
             VALUES ($1::text::uuid, $2, $3, $4::text::uuid, $5::text[]::uuid[], $6, $7, $8, $9)
             RETURNING id::text",
            &[
                &project_id,
                &title,
                &request,
                &new.lead_id,
                &members,
                &budget,
                &max_runs,
                &actor.kind,
                &actor.id,
            ],
        )
        .await?;
    let id: String = row.get(0);
    add_entry(&tx, &id, "request", actor, None, request).await?;
    audit::append(
        &tx,
        project_id,
        AuditEntry {
            actor: actor.clone(),
            action: "brief.opened".into(),
            target_kind: "brief".into(),
            target_id: id.clone(),
            data: audit::data(&json!({
                "title": title, "lead": new.lead_id, "members": members,
                "budget_usd": budget, "max_runs": max_runs,
                "chars": request.chars().count(),
            })),
        },
    )
    .await?;
    let lead_task = lead_task(title);
    wake(
        &tx,
        actor,
        project_id,
        &id,
        &new.lead_id,
        &lead_task,
        &format!("{id}:opened"),
    )
    .await?;
    tx.commit().await?;
    get(&**conn, project_id, &id).await
}

/// The project's briefs, newest first.
pub async fn list<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Brief>, Error> {
    let rows = c
        .query(
            "SELECT id::text FROM agent_runtime.briefs
             WHERE project_id = $1::text::uuid ORDER BY created_at DESC LIMIT 200",
            &[&project_id],
        )
        .await?;
    let mut out = Vec::new();
    for r in rows {
        let id: String = r.get(0);
        out.push(get(c, project_id, &id).await?);
    }
    Ok(out)
}

/// One brief, with its plan and what it has cost.
pub async fn get<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Result<Brief, Error> {
    let row = c
        .query_opt(
            "SELECT title, request, lead_id::text, members::text[], state, stopped_reason,
                    budget_usd, max_runs, created_at, updated_at, waiting_for
             FROM agent_runtime.briefs
             WHERE project_id = $1::text::uuid AND id::text = $2",
            &[&project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("brief {id}")))?;
    let lead_id: String = row.get(2);
    let member_ids: Vec<String> = row.get(3);
    let mut members = Vec::new();
    for m in &member_ids {
        members.push(member(c, project_id, m).await);
    }
    let (spent_usd, runs) = spent(c, project_id, id).await?;
    let working = c
        .query(
            "SELECT member_id::text, id::text FROM agent_runtime.runs
             WHERE project_id = $1::text::uuid AND status <> 'ended' AND $2 = ANY(labels)
             ORDER BY created_at",
            &[&project_id, &label(id)],
        )
        .await?
        .iter()
        .map(|r| Working {
            agent_id: r.get(0),
            run_id: r.get(1),
        })
        .collect();
    let proposal: String = c
        .query_opt(
            "SELECT text FROM agent_runtime.brief_entries
             WHERE brief_id::text = $1 AND kind = 'proposal' ORDER BY id DESC LIMIT 1",
            &[&id],
        )
        .await?
        .map(|r| r.get(0))
        .unwrap_or_default();
    let created_at: chrono::DateTime<chrono::Utc> = row.get(8);
    let updated_at: chrono::DateTime<chrono::Utc> = row.get(9);
    Ok(Brief {
        id: id.to_string(),
        title: row.get(0),
        request: row.get(1),
        lead: member(c, project_id, &lead_id).await,
        members,
        state: row.get(4),
        stopped_reason: row.get(5),
        waiting_for: row.get(10),
        budget_usd: row.get(6),
        max_runs: row.get(7),
        spent_usd,
        runs,
        working,
        pieces: pieces(c, project_id, id).await?,
        proposal,
        created_at: crate::gojson::time(&created_at),
        updated_at: crate::gojson::time(&updated_at),
    })
}

async fn pieces<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Result<Vec<Piece>, Error> {
    let rows = c
        .query(
            "SELECT number, title, assignee_id::text, done_when, state, result
             FROM agent_runtime.brief_pieces WHERE brief_id::text = $1 ORDER BY number",
            &[&id],
        )
        .await?;
    let mut out = Vec::new();
    for r in rows {
        let assignee: String = r.get(2);
        out.push(Piece {
            number: r.get(0),
            title: r.get(1),
            assignee: member(c, project_id, &assignee).await,
            done_when: r.get(3),
            state: r.get(4),
            result: r.get(5),
        });
    }
    Ok(out)
}

/// What a brief's runs have cost, and how many there were.
async fn spent<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Result<(f64, i64), Error> {
    let row = c
        .query_one(
            "SELECT coalesce((SELECT sum(l.cost_usd) FROM agent_runtime.ledger_entries l
                              JOIN agent_runtime.runs r ON r.id = l.run_id
                              WHERE r.project_id = $1::text::uuid AND $2 = ANY(r.labels)), 0)::float8,
                    (SELECT count(*) FROM agent_runtime.runs
                     WHERE project_id = $1::text::uuid AND $2 = ANY(labels))",
            &[&project_id, &label(id)],
        )
        .await?;
    Ok((row.get(0), row.get(1)))
}

/// A brief's entries after `after`, oldest first.
pub async fn entries<C: GenericClient>(
    c: &C,
    project_id: &str,
    id: &str,
    after: Option<i64>,
) -> Result<Vec<Entry>, Error> {
    // The brief must be the project's.
    head(c, project_id, id).await?;
    let rows = c
        .query(
            "SELECT id, kind, by_kind, by_id, piece, text, at FROM agent_runtime.brief_entries
             WHERE brief_id::text = $1 AND id > $2 ORDER BY id LIMIT 500",
            &[&id, &after.unwrap_or(0)],
        )
        .await?;
    let mut out = Vec::new();
    for r in rows {
        out.push(entry_of(c, project_id, &r).await?);
    }
    Ok(out)
}

async fn entry_of<C: GenericClient>(
    c: &C,
    project_id: &str,
    r: &tokio_postgres::Row,
) -> Result<Entry, Error> {
    let by_kind: String = r.get(2);
    let by_id: String = r.get(3);
    let by_name = match by_kind.as_str() {
        "agent" => name_of(c, project_id, &by_id).await,
        "person" => c
            .query_opt(
                "SELECT name FROM agent_runtime.people WHERE id::text = $1",
                &[&by_id],
            )
            .await?
            .map(|r| r.get(0))
            .unwrap_or_else(|| "a person".into()),
        "key" => "An application".into(),
        _ => "Server".into(),
    };
    let at: chrono::DateTime<chrono::Utc> = r.get(6);
    Ok(Entry {
        id: r.get(0),
        kind: r.get(1),
        by_kind,
        by_id,
        by_name,
        piece: r.get(4),
        text: r.get(5),
        at: crate::gojson::time(&at),
    })
}

/// A brief's lead, members and state, locked for the transaction.
struct Head {
    title: String,
    lead_id: String,
    members: Vec<String>,
    state: String,
    budget_usd: f64,
    max_runs: i32,
    idle_turns: i32,
    /// Who opened it: told when it waits on a person.
    opened_by_kind: String,
    opened_by_id: String,
}

async fn head<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Result<Head, Error> {
    let row = c
        .query_opt(
            "SELECT title, lead_id::text, members::text[], state, budget_usd, max_runs,
                    idle_turns, opened_by_kind, opened_by_id
             FROM agent_runtime.briefs
             WHERE project_id = $1::text::uuid AND id::text = $2",
            &[&project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("brief {id}")))?;
    Ok(Head {
        title: row.get(0),
        lead_id: row.get(1),
        members: row.get(2),
        state: row.get(3),
        budget_usd: row.get(4),
        max_runs: row.get(5),
        idle_turns: row.get(6),
        opened_by_kind: row.get(7),
        opened_by_id: row.get(8),
    })
}

/// Tells the person who opened a brief, or the project's people when no
/// person did, that it waits on them or has stopped: one notice, cleared
/// when they answer, decide or stop it ([`answered`]).
async fn notify(
    tx: &Transaction<'_>,
    project_id: &str,
    id: &str,
    h: &Head,
    kind: &str,
    title: String,
    body: &str,
) -> Result<(), Error> {
    let people = if h.opened_by_kind == "person" {
        vec![h.opened_by_id.clone()]
    } else {
        crate::notices::people_of(tx, project_id).await?
    };
    let notice = agent_herald::Notice::new(kind, agent_herald::Severity::Action, &title)
        .body(&body.chars().take(2_000).collect::<String>())
        .key(&notice_key(id))
        .link(&format!("/briefs/{id}"));
    crate::notices::tell(tx, &people, &notice).await?;
    Ok(())
}

fn notice_key(id: &str) -> String {
    format!("brief:{id}:waits")
}

/// What a brief told a person of is over: its notice is cleared.
async fn answered(tx: &Transaction<'_>, id: &str) -> Result<(), Error> {
    crate::notices::acknowledge(tx, &notice_key(id)).await?;
    Ok(())
}

async fn locked(tx: &Transaction<'_>, project_id: &str, id: &str) -> Result<Head, Error> {
    tx.execute(
        "SELECT 1 FROM agent_runtime.briefs WHERE id::text = $1 FOR UPDATE",
        &[&id],
    )
    .await?;
    head(tx, project_id, id).await
}

fn ended(state: &str) -> bool {
    state == "done" || state == "stopped"
}

async fn add_entry(
    tx: &Transaction<'_>,
    id: &str,
    kind: &str,
    by: &Actor,
    piece: Option<i32>,
    text: &str,
) -> Result<(), Error> {
    tx.execute(
        "INSERT INTO agent_runtime.brief_entries (brief_id, kind, by_kind, by_id, piece, text)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6)",
        &[&id, &kind, &by.kind, &by.id, &piece, &text],
    )
    .await?;
    tx.execute(
        "UPDATE agent_runtime.briefs SET updated_at = now() WHERE id::text = $1",
        &[&id],
    )
    .await?;
    Ok(())
}

async fn set_state(tx: &Transaction<'_>, id: &str, state: &str, reason: &str) -> Result<(), Error> {
    tx.execute(
        "UPDATE agent_runtime.briefs SET state = $2, stopped_reason = $3, updated_at = now()
         WHERE id::text = $1",
        &[&id, &state, &reason],
    )
    .await?;
    Ok(())
}

fn record(project_id: &str, actor: &Actor, action: &str, id: &str, data: Value) -> AuditEntry {
    let _ = project_id;
    AuditEntry {
        actor: actor.clone(),
        action: action.into(),
        target_kind: "brief".into(),
        target_id: id.to_string(),
        data: audit::data(&data),
    }
}

/// Wakes an agent for a brief, unless the brief has spent its budget or
/// its runs, which stops it instead. Answers whether it woke.
async fn wake(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    agent_id: &str,
    task: &str,
    key: &str,
) -> Result<bool, Error> {
    let h = head(tx, project_id, id).await?;
    let (spent_usd, runs) = spent(tx, project_id, id).await?;
    let over = if spent_usd >= h.budget_usd {
        Some(format!(
            "its budget is spent: ${spent_usd:.2} of ${:.2}",
            h.budget_usd
        ))
    } else if runs >= i64::from(h.max_runs) {
        Some(format!("its {} runs are used", h.max_runs))
    } else {
        None
    };
    if let Some(why) = over {
        stop_in(tx, &server(), project_id, id, &why).await?;
        return Ok(false);
    }
    wakes::wake(
        tx,
        actor,
        project_id,
        SOURCE,
        &NewWake {
            agent_id: agent_id.to_string(),
            task: task.to_string(),
            labels: vec![label(id)],
            key: Some(key.to_string()),
            lane: Some(label(id)),
            ..NewWake::default()
        },
        None,
    )
    .await
}

async fn stop_in(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    why: &str,
) -> Result<(), Error> {
    let h = locked(tx, project_id, id).await?;
    if ended(&h.state) {
        return Ok(());
    }
    set_state(tx, id, "stopped", why).await?;
    add_entry(tx, id, "stopped", actor, None, why).await?;
    // Whoever asked for the stop knows of it: a person, or an application's
    // key. Only a stop by the server itself needs telling to people.
    if actor.kind == "person" || actor.kind == "key" {
        answered(tx, id).await?;
    } else {
        notify(
            tx,
            project_id,
            id,
            &h,
            "brief.stopped",
            format!("\u{201c}{}\u{201d} stopped", h.title),
            &format!("The brief stopped: {why}."),
        )
        .await?;
    }
    audit::append(
        tx,
        project_id,
        record(
            project_id,
            actor,
            "brief.stopped",
            id,
            json!({ "reason": why }),
        ),
    )
    .await?;
    Ok(())
}

/// A person, or an application's key, stops a brief: no agent is woken
/// for it again.
pub async fn stop(pool: &Pool, actor: &Actor, project_id: &str, id: &str) -> Result<Brief, Error> {
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let h = locked(&tx, project_id, id).await?;
    if ended(&h.state) {
        return Err(Error::Invalid(format!("the brief is already {}", h.state)));
    }
    let why = if actor.kind == "key" {
        "stopped by an application"
    } else {
        "stopped by a person"
    };
    stop_in(&tx, actor, project_id, id, why).await?;
    tx.commit().await?;
    get(&**conn, project_id, id).await
}

/// A person says something on a brief: kept, and the lead woken with it.
pub async fn say(
    pool: &Pool,
    actor: &Actor,
    project_id: &str,
    id: &str,
    text: &str,
) -> Result<Entry, Error> {
    let text = text.trim();
    if text.is_empty() || text.chars().count() > 10_000 {
        return Err(Error::Invalid("a message is 1 to 10,000 characters".into()));
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let h = locked(&tx, project_id, id).await?;
    if ended(&h.state) {
        return Err(Error::Invalid(format!("the brief is {}", h.state)));
    }
    add_entry(&tx, id, "said", actor, None, text).await?;
    if h.state == "waiting" {
        // The person answered: the lead takes it from here.
        let has_pieces: bool = tx
            .query_one(
                "SELECT EXISTS (SELECT 1 FROM agent_runtime.brief_pieces WHERE brief_id::text = $1)",
                &[&id],
            )
            .await?
            .get(0);
        let state = if has_pieces { "working" } else { "planning" };
        tx.execute(
            "UPDATE agent_runtime.briefs SET state = $2, waiting_for = '', idle_turns = 0,
                    updated_at = now()
             WHERE id::text = $1",
            &[&id, &state],
        )
        .await?;
        answered(&tx, id).await?;
    }
    let entry_id: i64 = tx
        .query_one(
            "SELECT max(id) FROM agent_runtime.brief_entries WHERE brief_id::text = $1",
            &[&id],
        )
        .await?
        .get(0);
    audit::append(
        &tx,
        project_id,
        record(
            project_id,
            actor,
            "brief.posted",
            id,
            json!({ "chars": text.chars().count() }),
        ),
    )
    .await?;
    if h.state != "proposed" {
        wake(
            &tx,
            actor,
            project_id,
            id,
            &h.lead_id,
            &lead_task(&h.title),
            &format!("{id}:said:{entry_id}"),
        )
        .await?;
    }
    tx.commit().await?;
    let row = conn
        .query_one(
            "SELECT id, kind, by_kind, by_id, piece, text, at FROM agent_runtime.brief_entries
             WHERE id = $1",
            &[&entry_id],
        )
        .await?;
    entry_of(&**conn, project_id, &row).await
}

/// A person decides the lead's proposal: approved ends the brief done;
/// returned, with a comment, wakes the lead with it.
pub async fn decide(
    pool: &Pool,
    actor: &Actor,
    project_id: &str,
    id: &str,
    approve: bool,
    comment: &str,
) -> Result<Brief, Error> {
    let comment = comment.trim();
    if !approve && comment.is_empty() {
        return Err(Error::Invalid(
            "a returned proposal needs a comment saying what to change".into(),
        ));
    }
    if comment.chars().count() > 10_000 {
        return Err(Error::Invalid(
            "a comment is at most 10,000 characters".into(),
        ));
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let h = locked(&tx, project_id, id).await?;
    if h.state != "proposed" {
        return Err(Error::Invalid(format!(
            "the brief has no proposal waiting; it is {}",
            h.state
        )));
    }
    answered(&tx, id).await?;
    if approve {
        set_state(&tx, id, "done", "").await?;
        add_entry(&tx, id, "approved", actor, None, comment).await?;
    } else {
        set_state(&tx, id, "working", "").await?;
        add_entry(&tx, id, "returned", actor, None, comment).await?;
    }
    audit::append(
        &tx,
        project_id,
        record(
            project_id,
            actor,
            "brief.decided",
            id,
            json!({ "decision": if approve { "approved" } else { "returned" },
                    "chars": comment.chars().count() }),
        ),
    )
    .await?;
    if !approve {
        let n: i64 = tx
            .query_one(
                "SELECT count(*) FROM agent_runtime.brief_entries
                 WHERE brief_id::text = $1 AND kind = 'returned'",
                &[&id],
            )
            .await?
            .get(0);
        wake(
            &tx,
            actor,
            project_id,
            id,
            &h.lead_id,
            &lead_task(&h.title),
            &format!("{id}:returned:{n}"),
        )
        .await?;
    }
    tx.commit().await?;
    get(&**conn, project_id, id).await
}

fn lead_task(title: &str) -> String {
    format!(
        "You lead the brief \u{201c}{title}\u{201d}. Read it above and decide the next step: hand out pieces with brief_plan, send one back with brief_assign, ask the person with brief_ask when only they can answer, or, when the results answer the request, write the result with brief_propose for a person to approve. End every run with one of these: a run that ends without one leaves the brief waiting. Do not do the members' pieces yourself unless you gave them to yourself."
    )
}

fn piece_task(title: &str, piece: i32, piece_title: &str) -> String {
    format!(
        "Your piece of the brief \u{201c}{title}\u{201d}: piece {piece}, \u{201c}{piece_title}\u{201d}. The brief is above. Do the piece, then hand in its result with brief_result (piece {piece}); if you cannot do it, say why with cannot set."
    )
}

// The agents' tools.

/// The brief tools a run may call: the lead's, and a member's
/// `brief_result`; none for a run of no brief, or of one that has ended.
pub async fn tools_for<C: GenericClient>(c: &C, run: &Run) -> Result<Vec<Tool>, Error> {
    let Some(id) = brief_of(run) else {
        return Ok(Vec::new());
    };
    let Ok(h) = head(c, &run.project_id, id).await else {
        return Ok(Vec::new());
    };
    let names: &[&str] = if run.agent_id == h.lead_id {
        &[
            "brief_plan",
            "brief_assign",
            "brief_ask",
            "brief_propose",
            "brief_result",
        ]
    } else {
        &["brief_result"]
    };
    Ok(definitions()
        .into_iter()
        .filter(|t| names.contains(&t.name.as_str()))
        .collect())
}

fn tool(name: &str, description: &str, input_schema: Value) -> Tool {
    Tool {
        name: name.into(),
        kind: "library".into(),
        description: description.into(),
        outside: false,
        input_schema,
        url: String::new(),
        needs_approval: false,
        // Its tools act on the server alone, never outside.
        sends: false,
        approval_hours: 0,
        decide_with: Default::default(),
    }
}

/// Every brief tool.
pub fn definitions() -> Vec<Tool> {
    let piece = json!({
        "type": "object",
        "properties": {
            "title": { "type": "string", "description": "What the piece is, in up to 200 characters." },
            "assignee": { "type": "string", "description": "Who does it: the name or id of a member of the brief, yours, or the head of another department, who then joins the brief." },
            "done_when": { "type": "string", "description": "What its result must hold, in up to 1,000 characters." },
        },
        "required": ["title", "assignee", "done_when"],
        "additionalProperties": false,
    });
    vec![
        tool(
            "brief_plan",
            "Hands out pieces of the brief you lead: each wakes its assignee, who works on it and hands in a result. Call it again to add pieces as the work goes on.",
            json!({
                "type": "object",
                "properties": {
                    "pieces": { "type": "array", "minItems": 1, "maxItems": 10, "items": piece },
                },
                "required": ["pieces"],
                "additionalProperties": false,
            }),
        ),
        tool(
            "brief_assign",
            "Sends a piece of the brief you lead back to work, to its assignee or another member, with what to change.",
            json!({
                "type": "object",
                "properties": {
                    "piece": { "type": "integer", "description": "The piece's number." },
                    "note": { "type": "string", "description": "What to change, in up to 2,000 characters." },
                    "assignee": { "type": "string", "description": "Another member to do it instead, by name or id." },
                },
                "required": ["piece", "note"],
                "additionalProperties": false,
            }),
        ),
        tool(
            "brief_result",
            "Hands in the result of a piece of a brief given to you, or says you cannot do it and why.",
            json!({
                "type": "object",
                "properties": {
                    "piece": { "type": "integer", "description": "The piece's number." },
                    "text": { "type": "string", "description": "The result, in up to 20,000 characters, or why you cannot." },
                    "cannot": { "type": "boolean", "description": "True when you cannot do the piece." },
                },
                "required": ["piece", "text"],
                "additionalProperties": false,
            }),
        ),
        tool(
            "brief_ask",
            "Asks the person who gave the brief you lead a question only they can answer. The brief waits for their answer, which wakes you; end this run after asking.",
            json!({
                "type": "object",
                "properties": {
                    "question": { "type": "string", "description": "The question, in up to 2,000 characters." },
                },
                "required": ["question"],
                "additionalProperties": false,
            }),
        ),
        tool(
            "brief_propose",
            "Ends the brief you lead with its result, for a person to approve or return with a comment. Only when no piece is still being worked on.",
            json!({
                "type": "object",
                "properties": {
                    "text": { "type": "string", "description": "The result, as the person should read it, in up to 20,000 characters." },
                },
                "required": ["text"],
                "additionalProperties": false,
            }),
        ),
    ]
}

/// Whether `name` is a brief tool.
pub fn is_tool(name: &str) -> bool {
    name.starts_with("brief_")
}

#[derive(Deserialize)]
struct PlanArgs {
    pieces: Vec<PieceArgs>,
}

#[derive(Deserialize)]
struct PieceArgs {
    title: String,
    assignee: String,
    done_when: String,
}

#[derive(Deserialize)]
struct AssignArgs {
    piece: i32,
    note: String,
    #[serde(default)]
    assignee: Option<String>,
}

#[derive(Deserialize)]
struct ResultArgs {
    piece: i32,
    text: String,
    #[serde(default)]
    cannot: bool,
}

#[derive(Deserialize)]
struct ProposeArgs {
    text: String,
}

#[derive(Deserialize)]
struct AskArgs {
    question: String,
}

/// Does a call of brief tool `name` for `run`. A refusal the agent can act
/// on is the call's answer; only the database failing is an error.
pub async fn call(
    pool: &Pool,
    run: &Run,
    name: &str,
    arguments: &Value,
) -> Result<Result<Value, String>, Error> {
    let Some(id) = brief_of(run).map(String::from) else {
        return Ok(Err(format!(
            "{name} is for a run of a brief, and this run is not one"
        )));
    };
    let answer = match name {
        "brief_plan" => match serde_json::from_value::<PlanArgs>(arguments.clone()) {
            Ok(a) => plan(pool, run, &id, a).await,
            Err(e) => return Ok(Err(format!("brief_plan's arguments: {e}"))),
        },
        "brief_assign" => match serde_json::from_value::<AssignArgs>(arguments.clone()) {
            Ok(a) => assign(pool, run, &id, a).await,
            Err(e) => return Ok(Err(format!("brief_assign's arguments: {e}"))),
        },
        "brief_result" => match serde_json::from_value::<ResultArgs>(arguments.clone()) {
            Ok(a) => result(pool, run, &id, a).await,
            Err(e) => return Ok(Err(format!("brief_result's arguments: {e}"))),
        },
        "brief_ask" => match serde_json::from_value::<AskArgs>(arguments.clone()) {
            Ok(a) => ask(pool, run, &id, a).await,
            Err(e) => return Ok(Err(format!("brief_ask's arguments: {e}"))),
        },
        "brief_propose" => match serde_json::from_value::<ProposeArgs>(arguments.clone()) {
            Ok(a) => propose(pool, run, &id, a).await,
            Err(e) => return Ok(Err(format!("brief_propose's arguments: {e}"))),
        },
        other => return Ok(Err(format!("{other} is not a brief tool"))),
    };
    match answer {
        Ok(v) => Ok(Ok(v)),
        Err(Error::Invalid(why) | Error::Forbidden(why) | Error::NotFound(why)) => Ok(Err(why)),
        Err(e) => Err(e),
    }
}

/// The member of the brief `who` names, by id or name, case aside.
async fn find_member<C: GenericClient>(
    c: &C,
    project_id: &str,
    h: &Head,
    who: &str,
) -> Result<String, Error> {
    let who = who.trim();
    let all: Vec<&String> = std::iter::once(&h.lead_id)
        .chain(h.members.iter())
        .collect();
    if let Some(id) = all.iter().find(|m| m.as_str() == who) {
        return Ok((*id).clone());
    }
    let mut names = Vec::new();
    for m in &all {
        let name = name_of(c, project_id, m).await;
        if name.eq_ignore_ascii_case(who) {
            return Ok((*m).clone());
        }
        names.push(name);
    }
    Err(Error::Invalid(format!(
        "{who} is not on this brief; its members are {}",
        names.join(", ")
    )))
}

/// Whom a lead hands a piece to: a member of the brief, or the head of
/// another department (the lead of another group), who then joins it,
/// recorded as `brief.joined`.
async fn reach(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    h: &mut Head,
    who: &str,
) -> Result<String, Error> {
    let not_member = match find_member(tx, project_id, h, who).await {
        Ok(m) => return Ok(m),
        Err(e) => e,
    };
    let who_t = who.trim();
    for (head_id, group) in heads(tx, project_id, &h.lead_id).await? {
        let name = name_of(tx, project_id, &head_id).await;
        if head_id == who_t || name.eq_ignore_ascii_case(who_t) {
            tx.execute(
                "UPDATE agent_runtime.briefs SET members = array_append(members, $2::text::uuid)
                 WHERE id::text = $1",
                &[&id, &head_id],
            )
            .await?;
            h.members.push(head_id.clone());
            add_entry(
                tx,
                id,
                "note",
                &server(),
                None,
                &format!("{name}, head of {group}, joins the brief."),
            )
            .await?;
            audit::append(
                tx,
                project_id,
                record(
                    project_id,
                    actor,
                    "brief.joined",
                    id,
                    json!({ "member": head_id, "group": group }),
                ),
            )
            .await?;
            return Ok(head_id);
        }
    }
    Err(not_member)
}

/// The heads of the departments other than the lead's own: each group's
/// lead, with the group's name.
async fn heads<C: GenericClient>(
    c: &C,
    project_id: &str,
    lead_id: &str,
) -> Result<Vec<(String, String)>, Error> {
    let own: Option<String> = agents::get(c, project_id, lead_id)
        .await
        .ok()
        .and_then(|a| a.member.place.group_id);
    let rows = c
        .query(
            "SELECT lead_id::text, name, id::text FROM agent_runtime.groups
             WHERE project_id::text = $1 AND lead_id IS NOT NULL AND lead_id::text <> $2
             ORDER BY name",
            &[&project_id, &lead_id],
        )
        .await?;
    Ok(rows
        .iter()
        .filter(|r| own.as_deref() != Some(r.get::<_, String>(2).as_str()))
        .map(|r| (r.get(0), r.get(1)))
        .collect())
}

async fn lead_only(run: &Run, h: &Head, name: &str) -> Result<(), Error> {
    if run.agent_id != h.lead_id {
        return Err(Error::Forbidden(format!(
            "only the brief's lead may call {name}"
        )));
    }
    if ended(&h.state) {
        return Err(Error::Invalid(format!("the brief is {}", h.state)));
    }
    if h.state == "proposed" {
        return Err(Error::Invalid(
            "the brief's proposal waits for a person; nothing more until they decide".into(),
        ));
    }
    if h.state == "waiting" {
        return Err(Error::Invalid(
            "the brief waits for a person's answer, which wakes you; end this run".into(),
        ));
    }
    Ok(())
}

async fn plan(pool: &Pool, run: &Run, id: &str, a: PlanArgs) -> Result<Value, Error> {
    let project_id = &run.project_id;
    let actor = agent_actor(&run.agent_id);
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let mut h = locked(&tx, project_id, id).await?;
    lead_only(run, &h, "brief_plan").await?;
    if a.pieces.is_empty() || a.pieces.len() > 10 {
        return Err(Error::Invalid(
            "a plan hands out 1 to 10 pieces at a time".into(),
        ));
    }
    let have: i64 = tx
        .query_one(
            "SELECT count(*) FROM agent_runtime.brief_pieces WHERE brief_id::text = $1",
            &[&id],
        )
        .await?
        .get(0);
    if have + a.pieces.len() as i64 > MAX_PIECES {
        return Err(Error::Invalid(format!(
            "a brief has at most {MAX_PIECES} pieces; it has {have}"
        )));
    }
    let mut lines = Vec::new();
    let mut handed = Vec::new();
    for (i, p) in a.pieces.iter().enumerate() {
        let title = p.title.trim();
        let done_when = p.done_when.trim();
        if title.is_empty() || title.chars().count() > 200 || done_when.chars().count() > 1_000 {
            return Err(Error::Invalid(
                "a piece's title is 1 to 200 characters, and what it must hold at most 1,000"
                    .into(),
            ));
        }
        let assignee = reach(&tx, &actor, project_id, id, &mut h, &p.assignee).await?;
        let number = (have + i as i64 + 1) as i32;
        tx.execute(
            "INSERT INTO agent_runtime.brief_pieces
               (brief_id, number, title, assignee_id, done_when)
             VALUES ($1::text::uuid, $2, $3, $4::text::uuid, $5)",
            &[&id, &number, &title, &assignee, &done_when],
        )
        .await?;
        let name = name_of(&*tx, project_id, &assignee).await;
        lines.push(format!(
            "{number}. {title} ({name}). Done when: {done_when}"
        ));
        handed.push((number, title.to_string(), assignee));
    }
    add_entry(&tx, id, "plan", &actor, None, &lines.join("\n")).await?;
    if h.state == "planning" {
        set_state(&tx, id, "working", "").await?;
    }
    audit::append(
        &tx,
        project_id,
        record(
            project_id,
            &actor,
            "brief.planned",
            id,
            json!({ "pieces": handed.len() }),
        ),
    )
    .await?;
    let mut woken = Vec::new();
    for (number, title, assignee) in &handed {
        if *assignee == run.agent_id {
            continue;
        }
        let task = piece_task(&h.title, *number, title);
        if wake(
            &tx,
            &actor,
            project_id,
            id,
            assignee,
            &task,
            &format!("{id}:piece:{number}:1"),
        )
        .await?
        {
            woken.push(*number);
        }
    }
    tx.commit().await?;
    Ok(json!({
        "pieces": handed.iter().map(|(n, t, _)| json!({ "number": n, "title": t })).collect::<Vec<_>>(),
        "woken": woken,
        "note": "Each assignee is woken for its piece; you are woken again when results come in. End this run now.",
    }))
}

async fn assign(pool: &Pool, run: &Run, id: &str, a: AssignArgs) -> Result<Value, Error> {
    let project_id = &run.project_id;
    let actor = agent_actor(&run.agent_id);
    let note = a.note.trim();
    if note.is_empty() || note.chars().count() > 2_000 {
        return Err(Error::Invalid("a note is 1 to 2,000 characters".into()));
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let mut h = locked(&tx, project_id, id).await?;
    lead_only(run, &h, "brief_assign").await?;
    let row = tx
        .query_opt(
            "SELECT title, assignee_id::text FROM agent_runtime.brief_pieces
             WHERE brief_id::text = $1 AND number = $2",
            &[&id, &a.piece],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("piece {} of this brief", a.piece)))?;
    let title: String = row.get(0);
    let assignee = match &a.assignee {
        Some(who) => reach(&tx, &actor, project_id, id, &mut h, who).await?,
        None => row.get(1),
    };
    tx.execute(
        "UPDATE agent_runtime.brief_pieces SET state = 'working', assignee_id = $3::text::uuid,
                updated_at = now()
         WHERE brief_id::text = $1 AND number = $2",
        &[&id, &a.piece, &assignee],
    )
    .await?;
    add_entry(&tx, id, "assigned", &actor, Some(a.piece), note).await?;
    audit::append(
        &tx,
        project_id,
        record(
            project_id,
            &actor,
            "brief.assigned",
            id,
            json!({ "piece": a.piece, "assignee": assignee }),
        ),
    )
    .await?;
    let times: i64 = tx
        .query_one(
            "SELECT count(*) FROM agent_runtime.brief_entries
             WHERE brief_id::text = $1 AND kind = 'assigned' AND piece = $2",
            &[&id, &a.piece],
        )
        .await?
        .get(0);
    let woke = assignee != run.agent_id
        && wake(
            &tx,
            &actor,
            project_id,
            id,
            &assignee,
            &piece_task(&h.title, a.piece, &title),
            &format!("{id}:piece:{}:{}", a.piece, times + 1),
        )
        .await?;
    tx.commit().await?;
    Ok(json!({ "piece": a.piece, "woken": woke }))
}

async fn result(pool: &Pool, run: &Run, id: &str, a: ResultArgs) -> Result<Value, Error> {
    let project_id = &run.project_id;
    let actor = agent_actor(&run.agent_id);
    let text = a.text.trim();
    if text.is_empty() || text.chars().count() > 20_000 {
        return Err(Error::Invalid("a result is 1 to 20,000 characters".into()));
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let h = locked(&tx, project_id, id).await?;
    if ended(&h.state) {
        return Err(Error::Invalid(format!("the brief is {}", h.state)));
    }
    hand_in(
        &tx,
        &actor,
        project_id,
        id,
        &h,
        &run.agent_id,
        a.piece,
        text,
        a.cannot,
    )
    .await?;
    tx.commit().await?;
    Ok(json!({ "piece": a.piece, "state": if a.cannot { "cannot" } else { "done" } }))
}

/// A piece's result handed in by its assignee, and the lead woken for it
/// unless the lead handed it in.
#[allow(clippy::too_many_arguments)]
async fn hand_in(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
    h: &Head,
    agent_id: &str,
    piece: i32,
    text: &str,
    cannot: bool,
) -> Result<(), Error> {
    let row = tx
        .query_opt(
            "SELECT assignee_id::text, state FROM agent_runtime.brief_pieces
             WHERE brief_id::text = $1 AND number = $2",
            &[&id, &piece],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("piece {piece} of this brief")))?;
    let assignee: String = row.get(0);
    let state: String = row.get(1);
    if assignee != agent_id {
        return Err(Error::Forbidden(format!(
            "piece {piece} is {}'s, not yours",
            name_of(tx, project_id, &assignee).await
        )));
    }
    if state != "working" {
        return Err(Error::Invalid(format!(
            "piece {piece} is already {state}; the lead sends it back if it needs more"
        )));
    }
    let new_state = if cannot { "cannot" } else { "done" };
    tx.execute(
        "UPDATE agent_runtime.brief_pieces SET state = $3, result = $4, updated_at = now()
         WHERE brief_id::text = $1 AND number = $2",
        &[&id, &piece, &new_state, &text],
    )
    .await?;
    add_entry(
        tx,
        id,
        if cannot { "cannot" } else { "result" },
        actor,
        Some(piece),
        text,
    )
    .await?;
    audit::append(
        tx,
        project_id,
        record(
            project_id,
            actor,
            "brief.result",
            id,
            json!({ "piece": piece, "state": new_state, "chars": text.chars().count() }),
        ),
    )
    .await?;
    if agent_id != h.lead_id && (h.state == "planning" || h.state == "working") {
        wake(
            tx,
            actor,
            project_id,
            id,
            &h.lead_id,
            &lead_task(&h.title),
            &format!(
                "{id}:result:{piece}:{}",
                chrono::Utc::now().timestamp_millis()
            ),
        )
        .await?;
    }
    Ok(())
}

async fn propose(pool: &Pool, run: &Run, id: &str, a: ProposeArgs) -> Result<Value, Error> {
    let project_id = &run.project_id;
    let actor = agent_actor(&run.agent_id);
    let text = a.text.trim();
    if text.is_empty() || text.chars().count() > 20_000 {
        return Err(Error::Invalid(
            "a proposal is 1 to 20,000 characters".into(),
        ));
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let h = locked(&tx, project_id, id).await?;
    lead_only(run, &h, "brief_propose").await?;
    let working: Vec<i32> = tx
        .query(
            "SELECT number FROM agent_runtime.brief_pieces
             WHERE brief_id::text = $1 AND state = 'working' ORDER BY number",
            &[&id],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    if !working.is_empty() {
        return Err(Error::Invalid(format!(
            "pieces {} are still being worked on: wait for their results, which wake you",
            working
                .iter()
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    set_state(&tx, id, "proposed", "").await?;
    add_entry(&tx, id, "proposal", &actor, None, text).await?;
    let lead = name_of(&*tx, project_id, &h.lead_id).await;
    notify(
        &tx,
        project_id,
        id,
        &h,
        "brief.proposed",
        format!("{lead} proposed a result for \u{201c}{}\u{201d}", h.title),
        text,
    )
    .await?;
    audit::append(
        &tx,
        project_id,
        record(
            project_id,
            &actor,
            "brief.proposed",
            id,
            json!({ "chars": text.chars().count() }),
        ),
    )
    .await?;
    tx.commit().await?;
    Ok(
        json!({ "state": "proposed", "note": "A person approves it or returns it with a comment. End this run now." }),
    )
}

async fn ask(pool: &Pool, run: &Run, id: &str, a: AskArgs) -> Result<Value, Error> {
    let project_id = &run.project_id;
    let actor = agent_actor(&run.agent_id);
    let question = a.question.trim();
    if question.is_empty() || question.chars().count() > 2_000 {
        return Err(Error::Invalid("a question is 1 to 2,000 characters".into()));
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let h = locked(&tx, project_id, id).await?;
    lead_only(run, &h, "brief_ask").await?;
    tx.execute(
        "UPDATE agent_runtime.briefs SET state = 'waiting', waiting_for = $2, idle_turns = 0,
                updated_at = now()
         WHERE id::text = $1",
        &[&id, &question],
    )
    .await?;
    add_entry(&tx, id, "asked", &actor, None, question).await?;
    let lead = name_of(&*tx, project_id, &h.lead_id).await;
    notify(
        &tx,
        project_id,
        id,
        &h,
        "brief.asked",
        format!("{lead} asks about \u{201c}{}\u{201d}", h.title),
        question,
    )
    .await?;
    audit::append(
        &tx,
        project_id,
        record(
            project_id,
            &actor,
            "brief.asked",
            id,
            json!({ "chars": question.chars().count() }),
        ),
    )
    .await?;
    tx.commit().await?;
    Ok(json!({ "state": "waiting", "note": "The person's answer wakes you. End this run now." }))
}

/// After a lead's run ended: when it handed nothing out, asked nothing and
/// proposed nothing, and no piece is being worked on, nothing would ever
/// wake the brief again. The lead is woken once more and told so; the
/// second time in a row, the brief waits for a person, who is told.
async fn lead_ended(tx: &Transaction<'_>, run: &Run, id: &str, h: &Head) -> Result<(), Error> {
    let project_id = &run.project_id;
    if h.state != "planning" && h.state != "working" {
        return Ok(());
    }
    let acted: bool = tx
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM agent_runtime.brief_entries
                            WHERE brief_id::text = $1 AND by_kind = 'agent' AND by_id = $2
                              AND at >= $3)",
            &[&id, &h.lead_id, &run.created_at],
        )
        .await?
        .get(0);
    let in_flight: bool = tx
        .query_one(
            "SELECT EXISTS (SELECT 1 FROM agent_runtime.brief_pieces
                            WHERE brief_id::text = $1 AND state = 'working'
                              AND assignee_id::text <> $2)",
            &[&id, &h.lead_id],
        )
        .await?
        .get(0);
    if acted || in_flight {
        tx.execute(
            "UPDATE agent_runtime.briefs SET idle_turns = 0 WHERE id::text = $1",
            &[&id],
        )
        .await?;
        return Ok(());
    }
    let lead = name_of(tx, project_id, &h.lead_id).await;
    let turns = h.idle_turns + 1;
    if turns >= 2 {
        let why = format!(
            "{lead}'s last two runs ended without handing out work, asking or proposing. Tell {lead} what to do next."
        );
        tx.execute(
            "UPDATE agent_runtime.briefs SET state = 'waiting', waiting_for = $2, idle_turns = $3,
                    updated_at = now()
             WHERE id::text = $1",
            &[&id, &why, &turns],
        )
        .await?;
        add_entry(tx, id, "note", &server(), None, &why).await?;
        notify(
            tx,
            project_id,
            id,
            h,
            "brief.stuck",
            format!("\u{201c}{}\u{201d} is stuck", h.title),
            &why,
        )
        .await?;
        audit::append(
            tx,
            project_id,
            record(
                project_id,
                &server(),
                "brief.stuck",
                id,
                json!({ "lead": h.lead_id }),
            ),
        )
        .await?;
        return Ok(());
    }
    tx.execute(
        "UPDATE agent_runtime.briefs SET idle_turns = $2 WHERE id::text = $1",
        &[&id, &turns],
    )
    .await?;
    add_entry(
        tx,
        id,
        "note",
        &server(),
        None,
        &format!("{lead}'s run ended without a next step; {lead} is woken once more."),
    )
    .await?;
    let task = format!(
        "{} Your last run on this brief ended without one of these steps, so nothing moved: take one now.",
        lead_task(&h.title)
    );
    wake(
        tx,
        &server(),
        project_id,
        id,
        &h.lead_id,
        &task,
        &format!("{id}:idle:{}", run.id),
    )
    .await?;
    Ok(())
}

/// After a brief run ended: a member's piece still being worked on takes
/// the run's answer as its result, or is marked as one it could not do,
/// so the lead is never left waiting on a run that is over.
pub async fn run_ended(pool: &Pool, run: &Run) -> Result<(), Error> {
    let Some(id) = brief_of(run).map(String::from) else {
        return Ok(());
    };
    let project_id = &run.project_id;
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let Ok(h) = locked(&tx, project_id, &id).await else {
        return Ok(());
    };
    if ended(&h.state) {
        return Ok(());
    }
    if run.agent_id == h.lead_id {
        lead_ended(&tx, run, &id, &h).await?;
        tx.commit().await?;
        return Ok(());
    }
    let open: Vec<i32> = tx
        .query(
            "SELECT number FROM agent_runtime.brief_pieces
             WHERE brief_id::text = $1 AND assignee_id::text = $2 AND state = 'working'
             ORDER BY number",
            &[&id, &run.agent_id],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    if open.is_empty() {
        return Ok(());
    }
    // Woken for one piece at a time unless its wakes merged; the run's
    // answer is the result of the first it left open.
    let piece = open[0];
    let answer = run.answer.trim();
    let actor = agent_actor(&run.agent_id);
    if run.outcome.as_deref() == Some("done") && !answer.is_empty() {
        let text: String = answer.chars().take(20_000).collect();
        hand_in(
            &tx,
            &actor,
            project_id,
            &id,
            &h,
            &run.agent_id,
            piece,
            &text,
            false,
        )
        .await?;
    } else {
        let why = match (run.outcome.as_deref(), run.reason.trim()) {
            (_, r) if !r.is_empty() => r.chars().take(300).collect::<String>(),
            (Some(o), _) => format!("its run ended {o}"),
            (None, _) => "its run ended".to_string(),
        };
        let text = format!("The run ended without a result: {why}.");
        hand_in(
            &tx,
            &server(),
            project_id,
            &id,
            &h,
            &run.agent_id,
            piece,
            &text,
            true,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

/// When a brief shift is held by the switch for woken work or a cap: the
/// brief is told why, once in a row.
pub async fn held(pool: &Pool, labels: &[String], reason: &str) -> Result<(), Error> {
    let Some(id) = labels.iter().find_map(|l| l.strip_prefix(LABEL)) else {
        return Ok(());
    };
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let last: Option<(String, String)> = tx
        .query_opt(
            "SELECT kind, text FROM agent_runtime.brief_entries
             WHERE brief_id::text = $1 ORDER BY id DESC LIMIT 1",
            &[&id],
        )
        .await?
        .map(|r| (r.get(0), r.get(1)));
    let text = format!("Waiting: {reason}.");
    if last != Some(("note".into(), text.clone())) {
        add_entry(&tx, id, "note", &server(), None, &text).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// For a run of a brief: the brief so far, as its run is given it in place
/// of a conversation. `None` for any other run.
pub async fn context<C: GenericClient>(c: &C, run: &Run) -> Result<Option<String>, Error> {
    let Some(id) = brief_of(run) else {
        return Ok(None);
    };
    let Ok(b) = get(c, &run.project_id, id).await else {
        return Ok(None);
    };
    let you_lead = run.agent_id == b.lead.id;
    let team: Vec<String> = std::iter::once(format!("{} (lead)", b.lead.name))
        .chain(b.members.iter().map(|m| m.name.clone()))
        .collect();
    let mut out = format!(
        "# The brief \u{201c}{}\u{201d}\n\n{}\n\nThe team: {}. Spent so far ${:.2} of ${:.2}, {} of {} runs.\n\n## The request\n\n{}\n",
        b.title,
        if you_lead {
            "You lead it: you plan it, hand out pieces, read the results and propose the result."
        } else {
            "You work on it; its lead hands out the pieces."
        },
        team.join(", "),
        b.spent_usd,
        b.budget_usd,
        b.runs,
        b.max_runs,
        b.request
    );
    if you_lead {
        let others: Vec<(String, String)> = heads(c, &run.project_id, &b.lead.id)
            .await?
            .into_iter()
            .filter(|(id, _)| !b.members.iter().any(|m| &m.id == id))
            .collect();
        if !others.is_empty() {
            let mut names = Vec::new();
            for (head_id, group) in &others {
                names.push(format!(
                    "{} ({group})",
                    name_of(c, &run.project_id, head_id).await
                ));
            }
            out.push_str(&format!(
                "\nYou may also hand a piece to the head of another department, who then joins: {}.\n",
                names.join(", ")
            ));
        }
    }
    if b.pieces.is_empty() {
        out.push_str("\n## The plan\n\nNo pieces yet.\n");
    } else {
        out.push_str("\n## The plan\n\n");
        for p in &b.pieces {
            let mine = if p.assignee.id == run.agent_id {
                ", yours"
            } else {
                ""
            };
            out.push_str(&format!(
                "{}. {} ({}{mine}, {}). Done when: {}\n",
                p.number, p.title, p.assignee.name, p.state, p.done_when
            ));
            if !p.result.is_empty() && (you_lead || p.assignee.id == run.agent_id) {
                let r: String = p.result.chars().take(ONE_CHARS).collect();
                out.push_str(&format!("   Result: {r}\n"));
            }
        }
    }
    // What people said, returns and notes, newest last.
    let rows = c
        .query(
            "SELECT id, kind, by_kind, by_id, piece, text, at FROM agent_runtime.brief_entries
             WHERE brief_id::text = $1 AND kind IN ('said', 'assigned', 'returned', 'approved', 'proposal', 'asked')
             ORDER BY id DESC LIMIT $2",
            &[&id, &CONTEXT_ENTRIES],
        )
        .await?;
    if !rows.is_empty() {
        out.push_str("\n## What was said\n\n");
        let mut lines = Vec::new();
        for r in rows.iter().rev() {
            let e = entry_of(c, &run.project_id, r).await?;
            let text: String = e.text.chars().take(ONE_CHARS).collect();
            let what = match e.kind.as_str() {
                "said" => format!("{} said: {text}", e.by_name),
                "assigned" => format!(
                    "{} sent piece {} back: {text}",
                    e.by_name,
                    e.piece.unwrap_or_default()
                ),
                "returned" => format!("{} returned the proposal: {text}", e.by_name),
                "approved" => format!("{} approved the proposal.", e.by_name),
                "asked" => format!("{} asked the person: {text}", e.by_name),
                _ => format!("{} proposed: {text}", e.by_name),
            };
            lines.push(what);
        }
        out.push_str(&lines.join("\n\n"));
        out.push('\n');
    }
    Ok(Some(out))
}

/// Whether a brief shift waits on a person: every wake from a brief.
pub fn is_source(source: &str) -> bool {
    source == SOURCE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_tools_are_known_by_name() {
        let names: Vec<String> = definitions().into_iter().map(|t| t.name).collect();
        assert_eq!(
            names,
            [
                "brief_plan",
                "brief_assign",
                "brief_result",
                "brief_ask",
                "brief_propose"
            ]
        );
        assert!(names.iter().all(|n| is_tool(n)));
        assert!(!is_tool("memory_recall"));
    }
}
