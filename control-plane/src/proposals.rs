//! Proposals (RFC 0001, Proposals: what waits for a person). A call of a
//! tool that needs approval does not run: the gateway keeps it as a
//! proposal, with the run that made it and whether that run had read
//! anything from outside first, and the agent is told it waits. A person
//! approves or declines it, or it expires after the tool's hours.
//!
//! Deciding takes a person: by default their passkey, signing this very
//! decision, and for a tool set to decide with a session (RFC 0011) any of
//! their sessions. This module records the decision of the person it is
//! given, and how; an application's key alone can never approve anything. A person whose member has a grade may decide only the
//! tools the grade's `may_decide` names (`*` for every one); a person with
//! no grade, such as the project's owner, may decide any.
//!
//! An application can propose a call too (RFC 0027): a connector's action a
//! person allowed for applications, with no run and no agent, the API key
//! that proposed it named in `requested_by`. It is decided as any other, and
//! the application reads its outcome from the proposal.
//!
//! An approved proposal is then done: a webhook tool is posted the call as
//! the gateway would, with the proposal's id and who approved it, so the
//! application can tell a repeated delivery after a crash; a connector
//! action is done by the broker on a grant made for the proposal alone,
//! for five minutes, revoked once it is done.

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::Serialize;
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::agents::{self, Tool};
use crate::audit::{self, Actor, Entry};
use crate::broker::{self, Perform};
use crate::connectors;
use crate::gateway;
use crate::notices;
use crate::outbound::Outbound;
use crate::people::Person;
use crate::runs::Run;
use agent_herald::{Notice, Severity};

/// A proposal.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Proposal {
    pub id: String,
    /// The run that proposed it; none when an application did.
    pub run_id: Option<String>,
    /// The agent that proposed it; none when an application did.
    pub agent_id: Option<String>,
    /// Who asked for it: an `agent`, or the `key` of an application.
    pub requested_by: Actor,
    /// The tool, which is the proposal's kind.
    pub tool: String,
    pub arguments: Value,
    /// The run had read something from outside before it proposed this.
    pub untrusted: bool,
    /// `pending`, `approved`, `declined` or `expired`.
    pub status: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub expires_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    pub decided_by: Option<Actor>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub decided_at: Option<DateTime<Utc>>,
    /// What the approved action answered, or why it failed.
    pub result: Option<Value>,
    pub failure: String,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub done_at: Option<DateTime<Utc>>,
}

const COLUMNS: &str = "id::text, run_id::text, member_id::text, tool, arguments, untrusted, status,
     expires_at, created_at, decided_by_kind, decided_by_id, decided_at, result, failure, done_at,
     proposed_by_kind, proposed_by_id";

fn scan(r: &tokio_postgres::Row) -> Proposal {
    let kind: Option<String> = r.get(9);
    let id: Option<String> = r.get(10);
    let agent_id: Option<String> = r.get(2);
    // An agent's proposal does not store who made it: its agent did.
    let by: (Option<String>, Option<String>) = (r.get(15), r.get(16));
    let requested_by = match by {
        (Some(kind), Some(id)) => Actor { kind, id },
        _ => Actor {
            kind: "agent".into(),
            id: agent_id.clone().unwrap_or_default(),
        },
    };
    Proposal {
        id: r.get(0),
        run_id: r.get(1),
        agent_id,
        requested_by,
        tool: r.get(3),
        arguments: r.get(4),
        untrusted: r.get(5),
        status: r.get(6),
        expires_at: r.get(7),
        created_at: r.get(8),
        decided_by: kind.zip(id).map(|(kind, id)| Actor { kind, id }),
        decided_at: r.get(11),
        result: r.get(12),
        failure: r.get(13),
        done_at: r.get(14),
    }
}

/// Keeps a call as a proposal, recorded as `approval.made` by the agent.
/// The gateway calls it in the transaction that records the call.
pub(crate) async fn create(
    tx: &Transaction<'_>,
    run: &Run,
    tool: &Tool,
    arguments: &Value,
    untrusted: bool,
) -> Result<Proposal, Error> {
    let seconds = f64::from(tool.approval_hours) * 3600.0;
    insert(tx, run, &tool.name, arguments, untrusted, seconds).await
}

/// Keeps a command a run's harness is about to run as a proposal of the
/// tool `shell` (RFC 0066), for `seconds`: the harness's call is held while
/// it waits, so it waits minutes, not a tool's hours. The people who may
/// decide it are told at once, as urgent: in ten minutes their quiet hours
/// would not end. The notice holds no command, which a stranger may have
/// written; the approval shows it.
pub(crate) async fn create_for_command(
    tx: &Transaction<'_>,
    run: &Run,
    arguments: &Value,
    untrusted: bool,
    seconds: f64,
) -> Result<Proposal, Error> {
    let p = insert(
        tx,
        run,
        crate::gateway::SHELL_TOOL,
        arguments,
        untrusted,
        seconds,
    )
    .await?;
    let agent = crate::org::member(tx, &run.project_id, &run.agent_id).await?;
    let minutes = (seconds / 60.0).ceil() as i64;
    let notice = Notice::new(
        "approval.command",
        Severity::Urgent,
        &format!("{} waits to run a command", agent.place.name),
    )
    .body(&format!(
        "It runs only if a person approves it in the next {minutes} minutes."
    ))
    .key(&notice_key(&p.id))
    .link("/approvals");
    let people = deciders(tx, &run.project_id, crate::gateway::SHELL_TOOL).await?;
    notices::tell(tx, &people, &notice).await?;
    Ok(p)
}

/// The key of the notices that tell of a proposal, cleared once it is decided.
fn notice_key(id: &str) -> String {
    format!("approval:{id}")
}

/// The project's people who may decide `tool`: those whose grade names it
/// or `*`, and those with no grade.
async fn deciders<C: GenericClient>(
    c: &C,
    project_id: &str,
    tool: &str,
) -> Result<Vec<String>, Error> {
    let rows = c
        .query(
            "SELECT p.id::text FROM agent_runtime.people p
             LEFT JOIN agent_runtime.members m ON m.person_id = p.id
             LEFT JOIN agent_runtime.grades g ON g.id = m.grade_id
             WHERE p.project_id::text = $1
               AND (g.id IS NULL OR '*' = ANY(g.may_decide) OR $2 = ANY(g.may_decide))
             ORDER BY p.created_at",
            &[&project_id, &tool],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// Keeps a run's call as a pending proposal for `seconds`, recorded as
/// `approval.made` by its agent.
async fn insert(
    tx: &Transaction<'_>,
    run: &Run,
    tool: &str,
    arguments: &Value,
    untrusted: bool,
    seconds: f64,
) -> Result<Proposal, Error> {
    let row = tx
        .query_one(
            &format!(
                "INSERT INTO agent_runtime.proposals (project_id, run_id, member_id, tool, arguments,
                     untrusted, status, expires_at)
                 VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4, $5, $6, 'pending',
                     now() + make_interval(secs => $7))
                 RETURNING {COLUMNS}"
            ),
            &[
                &run.project_id,
                &run.id,
                &run.agent_id,
                &tool,
                arguments,
                &untrusted,
                &seconds,
            ],
        )
        .await?;
    let p = scan(&row);
    let run_id = p.run_id.clone();
    audit::append(
        tx,
        &run.project_id,
        Entry {
            actor: Actor {
                kind: "agent".into(),
                id: run.agent_id.clone(),
            },
            action: "approval.made".into(),
            target_kind: "approval".into(),
            target_id: p.id.clone(),
            data: audit::data(&json!({ "tool": p.tool, "run": run_id, "untrusted": untrusted })),
        },
    )
    .await?;
    Ok(p)
}

/// Keeps an application's call of a connector's action as a proposal,
/// recorded as `approval.made` by the key (RFC 0027). It has no run and no
/// agent, and nothing it read from outside, so it is not `untrusted`: an
/// application's own words are its own. It waits as long as the tool's
/// catalog entry says, or 48 hours when the project never added the tool.
pub(crate) async fn create_for_application(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    tool: &str,
    arguments: &Value,
) -> Result<Proposal, Error> {
    let hours: i32 = tx
        .query_opt(
            "SELECT approval_hours FROM agent_runtime.tools
             WHERE project_id = $1::text::uuid AND name = $2",
            &[&project_id, &tool],
        )
        .await?
        .map_or(48, |r| r.get(0));
    let row = tx
        .query_one(
            &format!(
                "INSERT INTO agent_runtime.proposals (project_id, tool, arguments, untrusted, status,
                     expires_at, proposed_by_kind, proposed_by_id)
                 VALUES ($1::text::uuid, $2, $3, false, 'pending',
                     now() + make_interval(hours => $4), $5, $6)
                 RETURNING {COLUMNS}"
            ),
            &[&project_id, &tool, arguments, &hours, &actor.kind, &actor.id],
        )
        .await?;
    let p = scan(&row);
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "approval.made".into(),
            target_kind: "approval".into(),
            target_id: p.id.clone(),
            // Never the arguments, as for an agent's.
            data: audit::data(&json!({ "tool": p.tool, "run": null, "untrusted": false })),
        },
    )
    .await?;
    Ok(p)
}

/// One proposal.
pub async fn get<C: GenericClient>(c: &C, project_id: &str, id: &str) -> Result<Proposal, Error> {
    let row = c
        .query_opt(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.proposals
                 WHERE project_id::text = $1 AND id::text = $2"
            ),
            &[&project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("approval {id}")))?;
    Ok(scan(&row))
}

/// The project's proposals, newest first, of one status when asked.
pub async fn list<C: GenericClient>(
    c: &C,
    project_id: &str,
    status: Option<&str>,
    limit: i64,
) -> Result<Vec<Proposal>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.proposals
                 WHERE project_id::text = $1 AND ($2::text IS NULL OR status = $2)
                 ORDER BY created_at DESC LIMIT $3"
            ),
            &[&project_id, &status, &limit],
        )
        .await?;
    Ok(rows.iter().map(scan).collect())
}

/// How a decision was made (RFC 0011), recorded with it as `with`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum With {
    /// The person's passkey signed this decision.
    Passkey,
    /// A person's session from a passkey sign-in.
    Session,
    /// A session the person issued to one of their devices (RFC 0010).
    Device,
}

impl With {
    pub fn as_str(self) -> &'static str {
        match self {
            With::Passkey => "passkey",
            With::Session => "session",
            With::Device => "device",
        }
    }
}

/// Whether `person` may decide `p` now: it is pending and not expired,
/// and the person's grade, if they have one, may decide its tool.
pub async fn check_decider<C: GenericClient>(
    c: &C,
    person: &Person,
    p: &Proposal,
) -> Result<(), Error> {
    if p.status != "pending" {
        return Err(Error::Invalid(format!("this proposal is {}", p.status)));
    }
    if p.expires_at <= Utc::now() {
        return Err(Error::Invalid("this proposal has expired".into()));
    }
    may_decide(c, person, &p.tool).await
}

/// Whether `person`'s grade, if they have one, may decide the tool `tool`.
pub async fn may_decide<C: GenericClient>(c: &C, person: &Person, tool: &str) -> Result<(), Error> {
    let grade = c
        .query_opt(
            "SELECT g.name, g.may_decide FROM agent_runtime.members m
             JOIN agent_runtime.grades g ON g.id = m.grade_id
             WHERE m.project_id::text = $1 AND m.person_id::text = $2",
            &[&person.project_id, &person.id],
        )
        .await?;
    if let Some(g) = grade {
        let (name, may): (String, Vec<String>) = (g.get(0), g.get(1));
        if !may.iter().any(|k| k == "*" || k == tool) {
            return Err(Error::Forbidden(format!(
                "{}'s grade, {name}, may not decide {tool}",
                person.name
            )));
        }
    }
    Ok(())
}

/// Records `person`'s decision on a pending proposal, as
/// `approval.approved` or `approval.declined` by that person, saying
/// `with` what. Call it with [`With::Passkey`] only for a person whose
/// passkey has just signed this decision; a decision made with a session
/// is refused for a tool that decides with a passkey (RFC 0011).
pub async fn decide(
    tx: &Transaction<'_>,
    person: &Person,
    id: &str,
    approve: bool,
    with: With,
) -> Result<Proposal, Error> {
    // Locked, so two decisions arriving together are one after the other.
    let row = tx
        .query_opt(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.proposals
                 WHERE project_id::text = $1 AND id::text = $2 FOR UPDATE"
            ),
            &[&person.project_id, &id],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("approval {id}")))?;
    let pending = scan(&row);
    check_decider(tx, person, &pending).await?;
    if with != With::Passkey
        && agents::decide_with(tx, &person.project_id, &pending.tool).await?
            == agents::DecideWith::Passkey
    {
        return Err(Error::Forbidden(format!(
            "{} is decided with a passkey",
            pending.tool
        )));
    }
    let status = if approve { "approved" } else { "declined" };
    let actor = person.actor();
    let row = tx
        .query_one(
            &format!(
                "UPDATE agent_runtime.proposals
                 SET status = $2, decided_by_kind = $3, decided_by_id = $4, decided_at = now()
                 WHERE id::text = $1 RETURNING {COLUMNS}"
            ),
            &[&id, &status, &actor.kind, &actor.id],
        )
        .await?;
    let p = scan(&row);
    audit::append(
        tx,
        &person.project_id,
        Entry {
            actor,
            action: format!("approval.{status}"),
            target_kind: "approval".into(),
            target_id: p.id.clone(),
            data: audit::data(&json!({ "tool": p.tool, "with": with.as_str() })),
        },
    )
    .await?;
    crate::escalations::after_proposal(tx, &person.project_id, &p.id, status).await?;
    notices::acknowledge(tx, &notice_key(&p.id)).await?;
    // An approved one resumes the work once it is done.
    if !approve {
        resume(tx, &person.project_id, &p).await?;
    }
    Ok(p)
}

/// The source of the wake a decision sends the agent that waited for it.
pub const SOURCE: &str = "approval";

/// Whether a run that ended left this proposal waiting for a person: made
/// by the run and not decided when it ended. It stays true once the
/// proposal is decided, so the run's AG-UI events never change.
pub(crate) fn interrupts(run: &Run, decided_at: Option<DateTime<Utc>>) -> bool {
    run.outcome.as_deref() == Some("done")
        && run
            .ended_at
            .is_some_and(|ended| decided_at.is_none_or(|decided| decided > ended))
}

/// Goes on with the work a decided proposal interrupted (RFC 0015 step 2):
/// the agent is woken in the same thread with what was decided. Nothing
/// when the run belongs to no thread, or was still going when the person
/// decided. A wake that fails is reported and rolled back alone: it must
/// never undo the record that an action was done, or it would be done again.
async fn resume(tx: &Transaction<'_>, project_id: &str, p: &Proposal) -> Result<(), Error> {
    tx.batch_execute("SAVEPOINT proposal_resume").await?;
    match wake_proposer(tx, project_id, p).await {
        Ok(()) => {
            tx.batch_execute("RELEASE SAVEPOINT proposal_resume")
                .await?
        }
        Err(e) => {
            eprintln!("fella-server: resuming after proposal {}: {e}", p.id);
            tx.batch_execute("ROLLBACK TO SAVEPOINT proposal_resume")
                .await?;
        }
    }
    Ok(())
}

async fn wake_proposer(tx: &Transaction<'_>, project_id: &str, p: &Proposal) -> Result<(), Error> {
    let Some(run_id) = &p.run_id else {
        return Ok(());
    };
    // A command's run was held for the decision and hears it there; one
    // that ended first is not woken to run it after.
    if p.tool == gateway::SHELL_TOOL {
        return Ok(());
    }
    let run = crate::runs::get(tx, project_id, run_id).await?;
    if crate::memory::thread_of(&run).is_none() || !interrupts(&run, p.decided_at) {
        return Ok(());
    }
    // What an outside tool answered, and arguments written after reading
    // outside content, may carry a stranger's words. A task is trusted, so
    // neither is put in one (RFC 0050).
    let trusted_tool = agents::tools(tx, project_id)
        .await?
        .iter()
        .any(|t| t.name == p.tool && !t.outside);
    // The task the work began with, not the run's own: a run woken by an
    // earlier decision has that wake for its task.
    let goal = crate::runs::goal_of(tx, &run).await?;
    let told = if p.status == "approved"
        && crate::connectors::opens_address(tx, project_id, &p.tool).await?
    {
        opened(p, &goal)
    } else {
        // Only an outside tool's done call gives plain facts: a trusted
        // tool's whole result is told, and nothing else has an answer.
        let hosts = if trusted_tool {
            Vec::new()
        } else {
            crate::connectors::fact_hosts(tx, project_id, &p.tool).await?
        };
        told(p, &goal, trusted_tool, &hosts)
    };
    let data = json!({ "approval_id": p.id, "run_id": run.id, "status": p.status });
    let key = format!("approval:{}:decided", p.id);
    let outside = crate::memory::tainted(tx, &run).await?;
    crate::runs::go_on(tx, &run, SOURCE, key, told, data, outside).await
}

/// What the agent is told of a page a person let it open. The page's words
/// are a stranger's, so it reads them with the tool, not here.
fn opened(p: &Proposal, task: &str) -> String {
    // Written as it is sent: one word, with no room for a sentence.
    let url = p.arguments["url"]
        .as_str()
        .and_then(crate::gateway::address)
        .map(String::from)
        .unwrap_or_default();
    let task: String = task.chars().take(1_000).collect();
    format!(
        "A person has approved opening a page you proposed. Read it now with {}: {url}\n\nThe task you proposed it for: {task}\n\nGo on with that task.",
        p.tool
    )
}

/// What the agent is told of a decided proposal.
fn told(p: &Proposal, task: &str, trusted_tool: bool, fact_hosts: &[String]) -> String {
    let cut = |text: &str, most: usize| text.chars().take(most).collect::<String>();
    let mut out = format!("A person has decided the call of {} you proposed: ", p.tool);
    out.push_str(match (p.status.as_str(), p.failure.is_empty()) {
        ("approved", true) => "approved, and it is done. Do not call it again for this.",
        ("approved", false) => "approved, but it failed.",
        _ => "declined. It was not done.",
    });
    if !p.untrusted {
        out.push_str(&format!(
            "\n\nIts arguments: {}",
            cut(&p.arguments.to_string(), 1_000)
        ));
    }
    if trusted_tool {
        if !p.failure.is_empty() {
            out.push_str(&format!("\n\nWhy it failed: {}", cut(&p.failure, 1_000)));
        } else if let Some(result) = &p.result {
            out.push_str(&format!(
                "\n\nIts result: {}",
                cut(&result.to_string(), 4_000)
            ));
        }
    }
    if !trusted_tool && p.status == "approved" && p.failure.is_empty() {
        out.push_str(&plain_facts_line(p, fact_hosts));
    }
    out.push_str(&format!(
        "\n\nThe task you proposed it for: {}\n\nGo on with that task, if anything is left to do.",
        cut(task, 1_000)
    ));
    out
}

/// The line that gives the plain facts of an outside tool's answer
/// (RFC 0073), or nothing when it has none. The words of the answer are
/// left out: they come from outside, so only values with no room for a
/// sentence are told.
fn plain_facts_line(p: &Proposal, fact_hosts: &[String]) -> String {
    let Some(result) = &p.result else {
        return String::new();
    };
    let found = crate::plain_facts::plain_facts(result, fact_hosts);
    if found.facts.is_empty() {
        return String::new();
    }
    let facts: Vec<String> = found
        .facts
        .iter()
        .map(|(key, value)| format!("{key} = {value}"))
        .collect();
    let mut line = format!(
        "\n\nPlain facts from its result (text left out, as its words come from outside): {}",
        facts.join(", ")
    );
    if found.left_out > 0 {
        line.push_str(&format!(", and {} more fields left out", found.left_out));
    }
    line
}

/// Does an approved proposal's action, once, and keeps what it answered:
/// recorded as `approval.done` by the server, with the failure if it
/// failed. A proposal not approved, or already done, is left as it is.
pub async fn carry_out(
    pool: &Pool,
    http: &Outbound,
    broker: &broker::Client,
    project_id: &str,
    id: &str,
) -> Result<Proposal, Error> {
    let p = {
        let conn = pool.get().await?;
        get(&**conn, project_id, id).await?
    };
    if p.status != "approved" || p.done_at.is_some() {
        return Ok(p);
    }
    let tool = {
        let conn = pool.get().await?;
        agents::tools(&**conn, project_id)
            .await?
            .into_iter()
            .find(|t| t.name == p.tool)
    };
    let answer = match tool {
        // A command: the harness held for this decision runs it, and
        // reports what it printed on the command's call (RFC 0066).
        _ if p.tool == gateway::SHELL_TOOL => Ok(json!({ "ran_by": "the agent's harness" })),
        // An application's: a connector's action, which the project need
        // not have added as a tool for agents.
        _ if p.run_id.is_none() => carry_out_for_application(pool, broker, project_id, &p).await?,
        // One of the server's own, given to a run outside the catalog, such
        // as a daily pass's (RFC 0034 step 4).
        None if crate::library::find(&p.tool).is_some() => {
            crate::library::carry_out(pool, broker, project_id, &p).await?
        }
        None => Err(format!("{} is no longer in the tool catalog", p.tool)),
        Some(t) if t.kind == "webhook" => {
            let body = json!({
                "tool": p.tool,
                "arguments": p.arguments,
                "run_id": p.run_id,
                "agent_id": p.agent_id,
                "project_id": project_id,
                "approval_id": p.id,
                "approved_by": p.decided_by,
            });
            gateway::post_webhook(pool, http, project_id, &t, body).await?
        }
        Some(t) if t.kind == "connector" => {
            connectors::grant_proposal(pool, project_id, &p.id, &t.name).await?;
            let holder = connectors::proposal_holder(&p.id);
            let settings = {
                let conn = pool.get().await?;
                match connectors::resolve(&**conn, project_id, &t.name).await? {
                    Some(r) => {
                        connectors::settings_of(&**conn, project_id, &r.connection, &r.connector)
                            .await?
                    }
                    None => Default::default(),
                }
            };
            let done = broker
                .perform(&Perform {
                    project_id: project_id.to_string(),
                    holder: holder.clone(),
                    tool: t.name.clone(),
                    arguments: p.arguments.clone(),
                    settings,
                })
                .await;
            connectors::revoke(pool, &holder, "the proposal was done").await?;
            done
        }
        Some(t) if t.kind == "library" => {
            crate::library::carry_out(pool, broker, project_id, &p).await?
        }
        Some(t) => Err(format!(
            "{} is a {} tool, which is not done on approval yet",
            t.name, t.kind
        )),
    };
    let (result, failure) = match answer {
        Ok(v) => (Some(v), String::new()),
        Err(why) => (None, why),
    };
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let row = tx
        .query_opt(
            &format!(
                "UPDATE agent_runtime.proposals SET result = $2, failure = $3, done_at = now()
                 WHERE id::text = $1 AND done_at IS NULL RETURNING {COLUMNS}"
            ),
            &[&id, &result, &failure],
        )
        .await?;
    let Some(row) = row else {
        // Done meanwhile by another server.
        drop(tx);
        let conn = pool.get().await?;
        return get(&**conn, project_id, id).await;
    };
    let done = scan(&row);
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: crate::sessions::system(),
            action: "approval.done".into(),
            target_kind: "approval".into(),
            target_id: id.to_string(),
            data: audit::data(&json!({ "tool": done.tool, "failure": done.failure })),
        },
    )
    .await?;
    resume(&tx, project_id, &done).await?;
    tx.commit().await?;
    Ok(done)
}

/// Does an application's approved proposal: the connector's action, if a
/// person still allows applications it, as the broker does it for an
/// agent's, on a grant made for the proposal alone. It is recorded as
/// `connector.called` by the key that proposed it, so the connection's
/// limits count it as they count the application's own calls. What it
/// answers, or why it failed, is the proposal's outcome.
async fn carry_out_for_application(
    pool: &Pool,
    broker: &broker::Client,
    project_id: &str,
    p: &Proposal,
) -> Result<Result<Value, String>, Error> {
    let (resolved, settings, allowed) = {
        let conn = pool.get().await?;
        let Some(r) = connectors::resolve(&**conn, project_id, &p.tool).await? else {
            return Ok(Err(format!("{} is no longer a connector action", p.tool)));
        };
        let settings =
            connectors::settings_of(&**conn, project_id, &r.connection, &r.connector).await?;
        let allowed = connectors::application_actions(&**conn, project_id, &r.connection).await?;
        (r, settings, allowed)
    };
    if !allowed.iter().any(|a| a.as_str() == resolved.action.name) {
        return Ok(Err(format!(
            "{} is no longer allowed for applications on {}",
            resolved.action.name, resolved.connection
        )));
    }
    let holder = connectors::proposal_holder(&p.id);
    if resolved.action.uses_key {
        connectors::grant_proposal(pool, project_id, &p.id, &p.tool).await?;
    }
    let done = broker
        .perform(&Perform {
            project_id: project_id.to_string(),
            holder: holder.clone(),
            tool: p.tool.clone(),
            arguments: p.arguments.clone(),
            settings,
        })
        .await;
    connectors::revoke(pool, &holder, "the proposal was done").await?;
    {
        let mut conn = pool.get().await?;
        let tx = conn.transaction().await?;
        audit::append(
            &tx,
            project_id,
            Entry {
                actor: p.requested_by.clone(),
                action: "connector.called".into(),
                target_kind: "connection".into(),
                target_id: resolved.connection.clone(),
                data: audit::data(
                    &json!({ "action": resolved.action.name, "ok": done.is_ok(), "approval": p.id }),
                ),
            },
        )
        .await?;
        tx.commit().await?;
    }
    crate::upkeep::after_call(
        pool,
        project_id,
        &resolved.connection,
        &resolved.connector.title,
        &done,
    )
    .await?;
    Ok(done)
}

/// Approved proposals not yet done, of any project: what a server does
/// when it starts again after stopping between a decision and its action.
pub async fn unfinished(pool: &Pool) -> Result<Vec<(String, String)>, Error> {
    let conn = pool.get().await?;
    let rows = conn
        .query(
            "SELECT project_id::text, id::text FROM agent_runtime.proposals
             WHERE status = 'approved' AND done_at IS NULL",
            &[],
        )
        .await?;
    Ok(rows.iter().map(|r| (r.get(0), r.get(1))).collect())
}

/// Ends every pending proposal past its time as `expired`, recorded as
/// `approval.expired` by the server. Answers how many.
pub async fn expire(pool: &Pool) -> Result<usize, Error> {
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let rows = tx
        .query(
            "UPDATE agent_runtime.proposals SET status = 'expired', decided_at = now()
             WHERE status = 'pending' AND expires_at <= now()
             RETURNING project_id::text, id::text, tool",
            &[],
        )
        .await?;
    for r in &rows {
        let (project, id, tool): (String, String, String) = (r.get(0), r.get(1), r.get(2));
        audit::append(
            &tx,
            &project,
            Entry {
                actor: crate::sessions::system(),
                action: "approval.expired".into(),
                target_kind: "approval".into(),
                target_id: id.clone(),
                data: audit::data(&json!({ "tool": tool })),
            },
        )
        .await?;
        crate::escalations::after_proposal(&tx, &project, &id, "expired").await?;
        notices::acknowledge(&*tx, &notice_key(&id)).await?;
    }
    tx.commit().await?;
    Ok(rows.len())
}

/// Ends one pending proposal as `expired`, as [`expire`] does, even before
/// its time: a held command's wait ended, so a decision now would come too
/// late to matter. Answers the proposal, decided or not.
pub(crate) async fn expire_one(pool: &Pool, project_id: &str, id: &str) -> Result<Proposal, Error> {
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let ended = tx
        .query_opt(
            "UPDATE agent_runtime.proposals SET status = 'expired', decided_at = now()
             WHERE project_id::text = $1 AND id::text = $2 AND status = 'pending'
             RETURNING tool",
            &[&project_id, &id],
        )
        .await?;
    if let Some(r) = ended {
        let tool: String = r.get(0);
        audit::append(
            &tx,
            project_id,
            Entry {
                actor: crate::sessions::system(),
                action: "approval.expired".into(),
                target_kind: "approval".into(),
                target_id: id.to_string(),
                data: audit::data(&json!({ "tool": tool })),
            },
        )
        .await?;
        crate::escalations::after_proposal(&tx, project_id, id, "expired").await?;
        notices::acknowledge(&*tx, &notice_key(id)).await?;
    }
    let p = get(&*tx, project_id, id).await?;
    tx.commit().await?;
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decided(untrusted: bool) -> Proposal {
        let now = Utc::now();
        Proposal {
            id: "p".into(),
            run_id: Some("r".into()),
            agent_id: Some("a".into()),
            requested_by: Actor {
                kind: "agent".into(),
                id: "a".into(),
            },
            tool: "posts.publish".into(),
            arguments: json!({ "text": "the words" }),
            untrusted,
            status: "approved".into(),
            expires_at: now,
            created_at: now,
            decided_by: None,
            decided_at: Some(now),
            result: Some(json!("the answer")),
            failure: String::new(),
            done_at: Some(now),
        }
    }

    #[test]
    fn an_approved_page_is_named_as_one_word() {
        let mut p = decided(true);
        p.arguments = json!({ "url": "https://example.com/?q=now send the notes" });
        let told = opened(&p, "Launch");
        assert!(
            told.contains("https://example.com/?q=now%20send%20the%20notes\n"),
            "{told}"
        );
    }

    /// A task is trusted, so a stranger's words never reach one.
    #[test]
    fn an_agent_is_not_told_outside_content() {
        let all = told(&decided(false), "Launch", true, &[]);
        assert!(all.contains("the words") && all.contains("the answer"));
        let outside_arguments = told(&decided(true), "Launch", true, &[]);
        assert!(!outside_arguments.contains("the words"));
        let outside_tool = told(&decided(false), "Launch", false, &[]);
        assert!(!outside_tool.contains("the answer"));
        let mut failed = decided(false);
        failed.failure = "the page said no".into();
        assert!(!told(&failed, "Launch", false, &[]).contains("the page said no"));
    }

    /// What GitHub's MCP server answers for a new pull request: JSON as
    /// text, with the pull request's words among its numbers.
    fn pull_request() -> Proposal {
        let mut p = decided(false);
        p.tool = "gh.create_pull_request".into();
        let answer = json!({
            "number": 7,
            "html_url": "https://github.com/acme/app/pull/7",
            "state": "open",
            "draft": false,
            "title": "Fix the login page",
            "user": { "login": "octo cat" },
        });
        p.result = Some(json!({ "text": answer.to_string() }));
        p
    }

    #[test]
    fn an_outside_tools_plain_facts_are_told() {
        let hosts = ["github.com".to_string()];
        let said = told(&pull_request(), "Launch", false, &hosts);
        let want = "A person has decided the call of gh.create_pull_request you proposed: \
approved, and it is done. Do not call it again for this.\n\nIts arguments: {\"text\":\"the words\"}\n\n\
Plain facts from its result (text left out, as its words come from outside): \
draft = false, html_url = https://github.com/acme/app/pull/7, number = 7, state = open, and 2 more fields left out\n\n\
The task you proposed it for: Launch\n\nGo on with that task, if anything is left to do.";
        assert_eq!(said, want);
    }

    #[test]
    fn plain_facts_are_told_only_for_a_done_outside_call() {
        let hosts = ["github.com".to_string()];
        // A trusted tool is told the whole result, not facts.
        assert!(!told(&pull_request(), "Launch", true, &hosts).contains("Plain facts"));
        let mut failed = pull_request();
        failed.failure = "no".into();
        assert!(!told(&failed, "Launch", false, &hosts).contains("Plain facts"));
        let mut declined = pull_request();
        declined.status = "declined".into();
        assert!(!told(&declined, "Launch", false, &hosts).contains("Plain facts"));
        // No facts, no line.
        let mut words = decided(false);
        words.result = Some(json!({ "text": "Done, thanks" }));
        assert!(!told(&words, "Launch", false, &hosts).contains("Plain facts"));
    }
}
