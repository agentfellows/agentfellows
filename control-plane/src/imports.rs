//! Past runs brought in from elsewhere: an application that ran its agents
//! before it used this server keeps their history by importing each run
//! that ended, with its ledger entries and tool calls, under the ids and
//! times it had. An imported run is ended already: it starts no session,
//! counts against today's budgets only if it happened today, and writes no
//! episode into memory, which is imported on its own.
//!
//! An import is idempotent by the run's id: the same run sent again is
//! answered as it was kept, and changes nothing. Each new one is recorded
//! as `run.imported`, with what came with it but not its text.

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::Value;
use tokio_postgres::Transaction;

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::budgets;
use crate::ledger;
use crate::runs::{self, Run};

/// How many ledger entries or tool calls one imported run may carry.
pub const MOST_ROWS: usize = 10_000;

/// A run that ended elsewhere.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PastRun {
    /// Its id where it ran, kept here.
    pub id: String,
    /// The agent, a member of this project.
    pub agent_id: String,
    #[serde(default)]
    pub revision: Option<i32>,
    pub task: String,
    /// How it ended: `done`, `error`, `stopped`, `refused`, `breaker`,
    /// `budget` or `lost`.
    pub outcome: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub answer: String,
    #[serde(default)]
    pub budget_usd: f64,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub harness: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    /// Who asked for it, as the application named them.
    pub created_by: Actor,
    #[serde(deserialize_with = "crate::time::deserialize")]
    pub created_at: DateTime<Utc>,
    #[serde(default, deserialize_with = "crate::time::deserialize_option")]
    pub started_at: Option<DateTime<Utc>>,
    #[serde(deserialize_with = "crate::time::deserialize")]
    pub ended_at: DateTime<Utc>,
    #[serde(default)]
    pub ledger: Vec<PastEntry>,
    #[serde(default)]
    pub tool_calls: Vec<PastCall>,
}

/// One metered model reply of a past run.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PastEntry {
    /// Its place in the run's session, unique in the run.
    pub seq: i64,
    pub model: String,
    #[serde(default)]
    pub input_tokens: i64,
    #[serde(default)]
    pub output_tokens: i64,
    #[serde(default)]
    pub cache_read_tokens: i64,
    #[serde(default)]
    pub cache_write_tokens: i64,
    pub cost_usd: f64,
    #[serde(default)]
    pub notional: bool,
    #[serde(default)]
    pub price_unknown: bool,
    #[serde(deserialize_with = "crate::time::deserialize")]
    pub occurred_at: DateTime<Utc>,
}

/// One tool call of a past run, refused or made.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PastCall {
    pub tool: String,
    pub arguments: Value,
    #[serde(default)]
    pub result: Option<Value>,
    #[serde(default)]
    pub refused_by: Option<String>,
    #[serde(deserialize_with = "crate::time::deserialize")]
    pub created_at: DateTime<Utc>,
}

/// What an import did: the run as kept, and whether it was new.
pub struct Imported {
    pub run: Run,
    pub new: bool,
}

const OUTCOMES: &[&str] = &[
    "done", "error", "stopped", "refused", "breaker", "budget", "lost", "time",
];

/// Imports one past run with its ledger entries and tool calls, or
/// answers the one kept already under its id.
pub async fn run(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    past: &PastRun,
) -> Result<Imported, Error> {
    check(past)?;
    // Another project's run under the same id is not this one's to see.
    let owner: Option<String> = tx
        .query_opt(
            "SELECT project_id::text FROM agent_runtime.runs WHERE id = $1::text::uuid",
            &[&past.id],
        )
        .await?
        .map(|r| r.get(0));
    match owner {
        Some(p) if p == project_id => {
            return Ok(Imported {
                run: runs::get(tx, project_id, &past.id).await?,
                new: false,
            });
        }
        Some(_) => return Err(Error::Exists("a run with this id".into())),
        None => {}
    }
    // Its settings may have changed since, or never been set here.
    let member = crate::agents::agent_member(tx, project_id, &past.agent_id).await?;
    tx.execute(
        "INSERT INTO agent_runtime.runs (id, project_id, member_id, revision, task, status, outcome,
             reason, answer, budget_usd, model, harness, session_id, labels, created_by_kind,
             created_by_id, created_at, started_at, ended_at)
         VALUES ($1::text::uuid, $2::text::uuid, $3::text::uuid, $4, $5, 'ended', $6, $7, $8, $9,
                 $10, $11, $12, $13, $14, $15, $16, $17, $18)",
        &[
            &past.id,
            &project_id,
            &past.agent_id,
            &past.revision,
            &past.task,
            &past.outcome,
            &past.reason,
            &past.answer,
            &past.budget_usd,
            &past.model,
            &past.harness,
            &past.session_id,
            &past.labels,
            &past.created_by.kind,
            &past.created_by.id,
            &past.created_at,
            &past.started_at,
            &past.ended_at,
        ],
    )
    .await?;
    let group = member.place.group_id.clone().unwrap_or_default();
    for e in &past.ledger {
        ledger::record(
            tx,
            &ledger::Entry {
                company_id: project_id.into(),
                session_id: past.session_id.clone().unwrap_or_default(),
                seq: e.seq,
                run_id: past.id.clone(),
                agent_id: past.agent_id.clone(),
                department_id: group.clone(),
                model: e.model.clone(),
                input_tokens: e.input_tokens,
                output_tokens: e.output_tokens,
                cache_read_tokens: e.cache_read_tokens,
                cache_write_tokens: e.cache_write_tokens,
                cost_usd: e.cost_usd,
                notional: e.notional,
                price_unknown: e.price_unknown,
                occurred_at: e.occurred_at,
            },
        )
        .await?;
    }
    for c in &past.tool_calls {
        tx.execute(
            "INSERT INTO agent_runtime.tool_calls
                 (project_id, run_id, tool, arguments, result, refused_by, created_at)
             VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5, $6, $7)",
            &[
                &project_id,
                &past.id,
                &c.tool,
                &c.arguments,
                &c.result,
                &c.refused_by,
                &c.created_at,
            ],
        )
        .await?;
    }
    let run = runs::get(tx, project_id, &past.id).await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "run.imported".into(),
            target_kind: "run".into(),
            target_id: past.id.clone(),
            data: audit::data(&serde_json::json!({
                "agent_id": past.agent_id,
                "outcome": past.outcome,
                "ended_at": crate::gojson::time(&past.ended_at),
                "ledger_entries": past.ledger.len(),
                "tool_calls": past.tool_calls.len(),
                "cost_usd": run.cost_usd,
            })),
        },
    )
    .await?;
    Ok(Imported { run, new: true })
}

/// What a past run must be before anything is written.
fn check(past: &PastRun) -> Result<(), Error> {
    let invalid = |why: &str| Err(Error::Invalid(why.into()));
    if past.task.trim().is_empty() || past.task.chars().count() > 20_000 {
        return invalid("a task is 1 to 20,000 characters");
    }
    if !OUTCOMES.contains(&past.outcome.as_str()) {
        return invalid("an outcome is done, error, stopped, refused, breaker, budget or lost");
    }
    if past.labels.len() > 10 || !past.labels.iter().all(|l| budgets::label_ok(l)) {
        return invalid(
            "a run has at most 10 labels, each 1 to 100 lower-case letters, digits, :, _, . and -",
        );
    }
    if past.ended_at < past.created_at || past.started_at.is_some_and(|s| s < past.created_at) {
        return invalid("a run ends, and starts, after it was asked for");
    }
    if past.ended_at > Utc::now() {
        return invalid("a past run ended before now");
    }
    if past.ledger.len() > MOST_ROWS || past.tool_calls.len() > MOST_ROWS {
        return invalid("a run carries at most 10,000 ledger entries and 10,000 tool calls");
    }
    let mut seqs: Vec<i64> = past.ledger.iter().map(|e| e.seq).collect();
    seqs.sort_unstable();
    if seqs.windows(2).any(|w| w[0] == w[1]) {
        return invalid("each ledger entry of a run has its own seq");
    }
    if past
        .ledger
        .iter()
        .any(|e| e.cost_usd < 0.0 || !e.cost_usd.is_finite())
    {
        return invalid("a cost is a number, nothing or more");
    }
    Ok(())
}
