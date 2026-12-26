//! Canvases (RFC 0074): what an agent shows a person with the tool `show`,
//! checked by [`crate::canvas`], kept with its run, and read back as
//! events and over `/v1`.
//!
//! `show` is a tool the server serves itself, as `subagent_run` is. It
//! answers at once: the person's answer to a question on the canvas comes
//! later, as a wake, so no sandbox is held while a person thinks.
//!
//! A canvas is made once, when its call is kept: the A2UI messages and the
//! text form stored with it are those of that day, whatever the server
//! becomes, so an old canvas still draws as it did.

use std::collections::{BTreeMap, HashMap};

use agent_guard::Call;
use deadpool_postgres::Pool;
use serde::Serialize;
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::agents::{Settings, Tool};
use crate::audit::{self, Actor, Entry};
use crate::canvas;
use crate::gateway::Answer;
use crate::runs::Run;

/// The tool's name.
pub const TOOL: &str = canvas::TOOL;

/// The rule a call refused for repair is recorded under. A call is the
/// second try when the run's previous `show` call was refused by it.
pub const REPAIR_RULE: &str = "canvas-repair";

/// The rule a call refused by a limit is recorded under.
pub const LIMIT_RULE: &str = "canvas-limit";

/// The most a `show` call's arguments may be, in bytes (RFC 0074 section 11).
pub const MAX_CALL_BYTES: usize = 256 * 1024;

/// The most canvases one run may keep.
pub const MAX_PER_RUN: i64 = 20;

/// The most the arguments of a run's canvases may come to, in bytes.
pub const MAX_RUN_BYTES: i64 = 1 << 20;

/// The tool, as the agent's harness is shown it: the catalog's own
/// description and whole schema.
pub fn tool() -> Tool {
    Tool {
        name: TOOL.into(),
        kind: "library".into(),
        description: canvas::SHOW_DESCRIPTION.into(),
        // A canvas goes to the project's own application and stays inside
        // the project: nothing leaves it here, and nothing is read from
        // outside (RFC 0050). The canvas carries a mark when the run read
        // outside content.
        outside: false,
        input_schema: canvas::show_schema(),
        url: String::new(),
        needs_approval: false,
        sends: false,
        approval_hours: 0,
        decide_with: Default::default(),
    }
}

/// The short name of the catalog an agent's runs show on, when `canvas` is on.
pub fn catalog_of(settings: &Settings) -> Option<&str> {
    settings.canvas.as_deref()
}

/// Whether `run` is given `show`: its agent has `canvas` on, it is not a
/// subagent (its answer goes up as text, and its parent shows what it
/// chooses), and when it was given its own tools (RFC 0043) they name it.
pub fn offered(settings: &Settings, run: &Run) -> bool {
    catalog_of(settings).is_some()
        && !run.subagent
        && run
            .tools
            .as_ref()
            .is_none_or(|own| own.iter().any(|t| t == TOOL))
}

/// What the gateway answers a `show` call. `raw` is the arguments as the
/// agent wrote them, when the caller has the text: a `serde_json::Value`
/// keeps an object's keys sorted, and the words of a canvas that must be
/// kept as text are better read in the order they were written.
///
/// The first call that fails the check is answered with what to fix,
/// nothing kept. A second failure in a row keeps a canvas of the agent's
/// words as plain text instead, marked `fallback`, so nobody is shown a
/// broken or empty canvas.
pub async fn show(
    pool: &Pool,
    run: &Run,
    history: &[Call],
    arguments: &Value,
    raw: Option<&str>,
) -> Result<Answer, Error> {
    let refuse = |rule: &str, why: String| Answer {
        decision: "denied",
        rule: Some(rule.to_string()),
        result: Err(why),
        stopped: false,
    };
    let bytes = raw.map_or_else(|| arguments.to_string().len(), str::len);
    if bytes > MAX_CALL_BYTES {
        return Ok(refuse(
            LIMIT_RULE,
            format!(
                "this call is {} KB, and one canvas may be at most {} KB: show less in it, \
                 or answer in text",
                bytes.div_ceil(1024),
                MAX_CALL_BYTES / 1024
            ),
        ));
    }

    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    // The run's row, locked, so calls made at once count each other and
    // each takes a number of its own.
    let pruned: i32 = tx
        .query_one(
            "SELECT canvases_pruned FROM agent_runtime.runs WHERE id::text = $1 FOR UPDATE",
            &[&run.id],
        )
        .await?
        .get(0);
    let kept = tx
        .query_one(
            "SELECT count(*), coalesce(max(n), 0), coalesce(sum(octet_length(answer::text)), 0)
             FROM agent_runtime.canvases WHERE run_id::text = $1",
            &[&run.id],
        )
        .await?;
    let (count, last, used): (i64, i32, i64) = (kept.get(0), kept.get(1), kept.get(2));
    if count >= MAX_PER_RUN {
        return Ok(refuse(
            LIMIT_RULE,
            format!(
                "this run has already shown {count} canvases, the most one run may: \
                 answer in text from here"
            ),
        ));
    }
    if used + bytes as i64 > MAX_RUN_BYTES {
        return Ok(refuse(
            LIMIT_RULE,
            format!(
                "this run's canvases would come to more than {} KB, the most one run may \
                 show: answer in text from here",
                MAX_RUN_BYTES / 1024
            ),
        ));
    }

    // The catalog the agent's revision is pinned to.
    let settings = agent_settings(&*tx, run).await?;
    let Some(name) = catalog_of(&settings) else {
        return Ok(refuse(
            LIMIT_RULE,
            "this agent does not show canvases: answer in text".into(),
        ));
    };
    let Some(catalog_id) = canvas::catalog_id(name) else {
        return Err(Error::Invalid(format!(
            "the catalog {name} is not one this server has"
        )));
    };

    // Past the numbers of canvases the prune deleted, so none is used twice.
    let n = last.max(pruned) + 1;
    let surface_id = format!("canvas_{n}");
    let (answer, messages, text, fallback) = match canvas::check(arguments) {
        Ok(()) => {
            let messages = canvas::flatten(arguments, &surface_id);
            let text = canvas::text_form(&messages);
            (arguments.clone(), messages, text, false)
        }
        Err(problems) => {
            // The run's previous `show`, whatever it did between: was it
            // refused for repair? Then this is the second try.
            let second = history
                .iter()
                .rev()
                .find(|c| c.tool == TOOL)
                .is_some_and(|c| c.refused_by.as_deref() == Some(REPAIR_RULE));
            if !second {
                let said = canvas::repair_message(&canvas::model_messages(&problems));
                return Ok(refuse(REPAIR_RULE, said));
            }
            let words = match raw {
                Some(raw) => canvas::salvage_json(raw),
                None => canvas::salvage(arguments),
            };
            let fell = canvas::fallback(&words, &surface_id);
            let answer = json!({ "blocks": [{ "component": "Text", "text": words }] });
            (answer, fell.messages, fell.text, true)
        }
    };

    let outside = crate::memory::tainted(&*tx, run).await?;
    let id: String = tx
        .query_one(
            "INSERT INTO agent_runtime.canvases
                 (project_id, run_id, n, catalog_id, answer, messages, text, fallback, outside)
             VALUES ($1::text::uuid, $2::text::uuid, $3, $4, $5, $6, $7, $8, $9)
             RETURNING id::text",
            &[
                &run.project_id,
                &run.id,
                &n,
                &catalog_id,
                &answer,
                &Value::Array(messages.clone()),
                &text,
                &fallback,
                &outside,
            ],
        )
        .await?
        .get(0);
    // Each question, listed by itself, so questions across runs are found
    // without opening every canvas. A fall-back canvas holds none.
    let questions = questions_of(&answer);
    for q in &questions {
        tx.execute(
            "INSERT INTO agent_runtime.canvas_questions
                 (canvas_id, block, kind, question, options, recommended, project_id)
             VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7::text::uuid)",
            &[
                &id,
                &q.block,
                &q.kind,
                &q.question,
                &q.options,
                &q.recommended,
                &run.project_id,
            ],
        )
        .await?;
    }
    audit::append(
        &tx,
        &run.project_id,
        Entry {
            actor: Actor {
                kind: "agent".into(),
                id: run.agent_id.clone(),
            },
            action: "canvas.shown".into(),
            target_kind: "canvas".into(),
            target_id: id,
            data: audit::data(&json!({
                "run_id": run.id,
                "n": n,
                "catalog": catalog_id,
                "bytes": answer.to_string().len(),
                "fallback": fallback,
                "outside": outside,
                "questions": questions.len(),
            })),
        },
    )
    .await?;
    tx.commit().await?;

    let message = if fallback {
        format!(
            "Canvas {n} could not be read after two tries, so your words were shown as plain \
             text instead. Do not call show again for this answer: go on in text."
        )
    } else if !questions.is_empty() {
        format!(
            "Canvas {n} is shown to the person. It holds a question: finish your turn now. \
             You will be woken with their answer, which may be minutes or days from now."
        )
    } else {
        format!("Canvas {n} is shown to the person.")
    };
    let mut result = json!({ "canvas": n, "shown": true, "message": message });
    if fallback {
        result["fallback"] = json!(true);
    }
    Ok(Answer {
        decision: "allowed",
        rule: None,
        result: Ok(result),
        stopped: false,
    })
}

/// The settings of the revision the run was started on.
async fn agent_settings<C: GenericClient>(c: &C, run: &Run) -> Result<Settings, Error> {
    let row = c
        .query_one(
            "SELECT settings FROM agent_runtime.agent_revisions
             WHERE member_id::text = $1 AND revision = $2",
            &[&run.agent_id, &run.revision],
        )
        .await?;
    serde_json::from_value(row.get(0)).map_err(|e| Error::Invalid(e.to_string()))
}

/// A question on a canvas, as `canvas_questions` keeps it.
struct Question {
    block: String,
    kind: &'static str,
    question: String,
    options: Value,
    recommended: Option<String>,
}

/// The `Decision` and `Confirm` blocks of a nested answer, under the ids
/// the flat form gives them (`decision_1`).
fn questions_of(answer: &Value) -> Vec<Question> {
    let mut out = Vec::new();
    for block in canvas::flatten_components(answer) {
        let (kind, options) = match block["component"].as_str() {
            Some("Decision") => {
                let options: Vec<Value> = block["options"]
                    .as_array()
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|o| json!({ "id": o["id"], "title": o["title"] }))
                    .collect();
                ("decide", Value::Array(options))
            }
            // A Confirm's two options are the catalog's own, not the agent's.
            Some("Confirm") => (
                "confirm",
                json!([
                    { "id": "proceed", "title": "Go ahead" },
                    { "id": "stop", "title": "Stop" }
                ]),
            ),
            _ => continue,
        };
        out.push(Question {
            block: block["id"].as_str().unwrap_or_default().to_string(),
            kind,
            question: block["question"].as_str().unwrap_or_default().to_string(),
            options,
            recommended: block["recommended"].as_str().map(String::from),
        });
    }
    out
}

/// One canvas, as `/v1` and the run's events give it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Canvas {
    pub id: String,
    pub n: i32,
    #[serde(rename = "surfaceId")]
    pub surface_id: String,
    #[serde(rename = "catalogId")]
    pub catalog_id: String,
    /// The nested input, as it passed the check: what the React component takes.
    pub answer: Value,
    /// The A2UI messages, for `<agent-canvas>`.
    pub messages: Vec<Value>,
    /// The text form, Markdown, for a page that cannot draw the rest.
    pub text: String,
    /// The agent's words as plain text, kept after two failed tries.
    pub fallback: bool,
    /// The run had read outside content when it was kept.
    pub outside: bool,
    /// What people answered to its questions: the question's block to
    /// `{ choice, declined?, note? }`.
    pub answers: Value,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: chrono::DateTime<chrono::Utc>,
}

impl Canvas {
    /// The `value` of the `canvas` AG-UI event (RFC 0074 section 6).
    pub fn event_value(&self) -> Value {
        json!({
            "id": self.id,
            "n": self.n,
            "surfaceId": self.surface_id,
            "catalogId": self.catalog_id,
            "messages": self.messages,
            "text": self.text,
            "fallback": self.fallback,
            "outside": self.outside,
            "answers": self.answers,
        })
    }
}

const COLUMNS: &str =
    "id::text, n, catalog_id, answer, messages, text, fallback, outside, created_at";

fn scan(r: &tokio_postgres::Row) -> Canvas {
    let messages: Value = r.get(4);
    let n: i32 = r.get(1);
    Canvas {
        id: r.get(0),
        n,
        surface_id: format!("canvas_{n}"),
        catalog_id: r.get(2),
        answer: r.get(3),
        messages: messages.as_array().cloned().unwrap_or_default(),
        text: r.get(5),
        fallback: r.get(6),
        outside: r.get(7),
        answers: json!({}),
        created_at: r.get(8),
    }
}

/// The canvases of a run, in the order they were shown, each with its answers.
pub async fn of_run<C: GenericClient>(c: &C, run_id: &str) -> Result<Vec<Canvas>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {COLUMNS} FROM agent_runtime.canvases WHERE run_id::text = $1 ORDER BY n"
            ),
            &[&run_id],
        )
        .await?;
    let mut canvases: Vec<Canvas> = rows.iter().map(scan).collect();
    let answered = c
        .query(
            "SELECT a.canvas_id::text, a.block, a.context FROM agent_runtime.canvas_answers a
             JOIN agent_runtime.canvases c ON c.id = a.canvas_id
             WHERE c.run_id::text = $1 ORDER BY a.answered_at",
            &[&run_id],
        )
        .await?;
    let mut by_canvas: HashMap<String, serde_json::Map<String, Value>> = HashMap::new();
    for r in &answered {
        by_canvas
            .entry(r.get(0))
            .or_default()
            .insert(r.get(1), r.get(2));
    }
    for canvas in &mut canvases {
        if let Some(answers) = by_canvas.remove(&canvas.id) {
            canvas.answers = Value::Object(answers);
        }
    }
    Ok(canvases)
}

/// The run's canvas number `n`: not found when the run never showed one,
/// gone when it did and the prune of `canvas_days` deleted it.
pub async fn get<C: GenericClient>(c: &C, run_id: &str, n: i32) -> Result<Canvas, Error> {
    match of_run(c, run_id)
        .await?
        .into_iter()
        .find(|canvas| canvas.n == n)
    {
        Some(canvas) => Ok(canvas),
        None => Err(missing(c, run_id, n).await?),
    }
}

/// The error for a canvas that is not there: gone when the prune deleted
/// it (its number is no more than the run's high-water mark), else not found.
async fn missing<C: GenericClient>(c: &C, run_id: &str, n: i32) -> Result<Error, Error> {
    let pruned: i32 = c
        .query_one(
            "SELECT canvases_pruned FROM agent_runtime.runs WHERE id::text = $1",
            &[&run_id],
        )
        .await?
        .get(0);
    Ok(if n >= 1 && n <= pruned {
        Error::Gone(format!(
            "canvas {n} of this run was deleted, as the project's canvas_days asks"
        ))
    } else {
        Error::NotFound(format!("canvas {n} of this run"))
    })
}

/// The source of the wake a person's answer sends the agent that asked.
pub const SOURCE: &str = "canvas";

/// Why an answer was refused. The server turns each into its own status
/// and code; `Failed` is the server's own trouble, not the caller's.
#[derive(Debug)]
pub enum Refused {
    /// The choice is not one the canvas offered, or is not shaped as one.
    Choice(canvas::ChoiceError),
    /// The question was answered another way first; this is that answer.
    AlreadyAnswered(Value),
    /// The run was stopped by a person or the kill switch.
    Stopped,
    Failed(Error),
}

impl From<Error> for Refused {
    fn from(e: Error) -> Refused {
        Refused::Failed(e)
    }
}

impl From<tokio_postgres::Error> for Refused {
    fn from(e: tokio_postgres::Error) -> Refused {
        Refused::Failed(e.into())
    }
}

/// What a kept answer looks like to the caller.
#[derive(Debug)]
pub struct Replied {
    /// `{ choice, declined?, note? }`, as kept.
    pub context: Value,
    /// This request was a repeat of the answer already kept.
    pub already: bool,
    /// The agent has been woken for this answer: by this request, or, for
    /// a repeat, by the first, whose wake is tried again if it failed.
    /// False while the run is still going (its end wakes the agent), for
    /// a stopped run, and when a wake failed.
    pub woken: bool,
}

/// A person's answer to the question `block` of the run's canvas `n`
/// (RFC 0074 section 8), in the caller's transaction. The caller commits
/// when this returns `Ok`, and drops the transaction when it refuses.
///
/// The run's row is locked, as `show` locks it. Two answers made at once
/// are then one after the other, so the second sees the first and is a
/// repeat or a 409, and the run cannot end between reading its state and
/// keeping the answer (its end would then wake nobody for it).
pub async fn answer(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    run_id: &str,
    n: i32,
    block: &str,
    body: &Value,
) -> Result<Replied, Refused> {
    let found = tx
        .query_opt(
            "SELECT 1 FROM agent_runtime.runs
             WHERE project_id = $1::text::uuid AND id::text = $2 FOR UPDATE",
            &[&project_id, &run_id],
        )
        .await?;
    if found.is_none() {
        return Err(Error::NotFound(format!("run {run_id}")).into());
    }
    let run = crate::runs::get(tx, project_id, run_id).await?;
    let Some(row) = tx
        .query_opt(
            "SELECT id::text, messages, outside FROM agent_runtime.canvases
             WHERE run_id::text = $1 AND n = $2",
            &[&run_id, &n],
        )
        .await?
    else {
        return Err(missing(tx, run_id, n).await?.into());
    };
    let (canvas_id, messages, outside): (String, Value, bool) =
        (row.get(0), row.get(1), row.get(2));
    let messages: Vec<Value> = messages.as_array().cloned().unwrap_or_default();

    // The choice must be one the canvas offered. Its message is made now
    // to check it, and made again when the agent is woken.
    let context = canvas::kept_context(body).map_err(Refused::Choice)?;
    let told = choice_text(tx, &canvas_id, n, block, &messages, &context).await?;

    let cancelled =
        run.status == "ended" && run.outcome.as_deref() == Some(crate::runs::outcome::CANCELLED);
    let first = tx
        .query_opt(
            "SELECT context FROM agent_runtime.canvas_answers
             WHERE canvas_id::text = $1 AND block = $2",
            &[&canvas_id, &block],
        )
        .await?;
    if let Some(first) = first {
        let first: Value = first.get(0);
        if first != context {
            return Err(Refused::AlreadyAnswered(first));
        }
        // The same answer again. The wake's key names one event, so when
        // the first request woke the agent this changes nothing, and when
        // that wake failed it is tried once more.
        let woken = if run.status == "ended" && !cancelled {
            wake(tx, &run, &canvas_id, block, told, outside).await
        } else {
            false
        };
        return Ok(Replied {
            context: first,
            already: true,
            woken,
        });
    }
    if cancelled {
        return Err(Refused::Stopped);
    }

    tx.execute(
        "INSERT INTO agent_runtime.canvas_answers (canvas_id, block, context, answered_by)
         VALUES ($1::text::uuid, $2, $3, $4)",
        &[
            &canvas_id,
            &block,
            &context,
            &format!("{}:{}", actor.kind, actor.id),
        ],
    )
    .await?;
    // Whether it was declined and how long the note was, and none of its words.
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "canvas.answered".into(),
            target_kind: "canvas".into(),
            target_id: canvas_id.clone(),
            data: audit::data(&json!({
                "run_id": run.id,
                "n": n,
                "block": block,
                "declined": context["declined"] == json!(true),
                "note_chars": context["note"].as_str().map_or(0, |t| t.chars().count()),
            })),
        },
    )
    .await?;

    // A run still going is woken when it ends (`wake_answers`).
    let woken = if run.status == "ended" {
        wake(tx, &run, &canvas_id, block, told, outside).await
    } else {
        false
    };
    Ok(Replied {
        context,
        already: false,
        woken,
    })
}

/// The agent's next message for a choice. The question's kind, from the
/// list kept with the canvas, names the action the drawer would have
/// raised; a block that is no question is asked as a `decide`, so the
/// check says what it is instead.
async fn choice_text(
    tx: &Transaction<'_>,
    canvas_id: &str,
    n: i32,
    block: &str,
    messages: &[Value],
    context: &Value,
) -> Result<String, Refused> {
    let kind = tx
        .query_opt(
            "SELECT kind FROM agent_runtime.canvas_questions
             WHERE canvas_id::text = $1 AND block = $2",
            &[&canvas_id, &block],
        )
        .await?
        .map_or_else(|| "decide".to_string(), |r| r.get::<_, String>(0));
    let name = if kind == "confirm" {
        "confirm"
    } else {
        "decide"
    };
    let action = json!({
        "name": name,
        "surfaceId": format!("canvas_{n}"),
        "sourceComponentId": block,
        "context": context,
    });
    canvas::choice_message(&action, messages).map_err(Refused::Choice)
}

/// Wakes the run's agent with the choice, once for the answer. A wake that
/// fails is reported and rolled back alone: it must never undo the record
/// that a person answered. Says whether the agent was woken.
async fn wake(
    tx: &Transaction<'_>,
    run: &Run,
    canvas_id: &str,
    block: &str,
    told: String,
    outside: bool,
) -> bool {
    let data = json!({ "canvas_id": canvas_id, "run_id": run.id, "block": block });
    let key = format!("canvas:{canvas_id}:{block}:answered");
    if tx.batch_execute("SAVEPOINT canvas_wake").await.is_err() {
        return false;
    }
    match crate::runs::go_on(tx, run, SOURCE, key, told, data, outside).await {
        Ok(()) => tx
            .batch_execute("RELEASE SAVEPOINT canvas_wake")
            .await
            .is_ok(),
        Err(e) => {
            eprintln!("fella-server: waking after an answer on canvas {canvas_id}: {e}");
            let _ = tx.batch_execute("ROLLBACK TO SAVEPOINT canvas_wake").await;
            false
        }
    }
}

/// Wakes the agent of a run that has just ended with the answers people
/// gave while it was going, one wake for each, in the order given (RFC
/// 0074 section 8). Each wake has the key its answer would have had, so
/// none is sent twice. The caller does not call this for a run stopped by
/// a person.
pub(crate) async fn wake_answers(tx: &Transaction<'_>, run: &Run) -> Result<(), Error> {
    let rows = tx
        .query(
            "SELECT c.id::text, c.n, c.messages, c.outside, a.block, a.context
             FROM agent_runtime.canvas_answers a
             JOIN agent_runtime.canvases c ON c.id = a.canvas_id
             WHERE c.run_id::text = $1 ORDER BY a.answered_at, c.n, a.block",
            &[&run.id],
        )
        .await?;
    for r in &rows {
        let (canvas_id, n, messages, outside): (String, i32, Value, bool) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        let (block, context): (String, Value) = (r.get(4), r.get(5));
        let messages: Vec<Value> = messages.as_array().cloned().unwrap_or_default();
        // Made once more from what was kept: it passed when it was posted.
        match choice_text(tx, &canvas_id, n, &block, &messages, &context).await {
            Ok(told) => {
                wake(tx, run, &canvas_id, &block, told, outside).await;
            }
            Err(Refused::Failed(e)) => return Err(e),
            Err(other) => eprintln!("fella-server: a kept answer no longer reads: {other:?}"),
        }
    }
    Ok(())
}

/// The text form of each canvas a run showed, in order: what a later run of
/// the conversation is given, so an agent woken days later remembers what
/// it showed.
pub async fn texts<C: GenericClient>(c: &C, run_id: &str) -> Result<Vec<String>, Error> {
    let rows = c
        .query(
            "SELECT text FROM agent_runtime.canvases WHERE run_id::text = $1 ORDER BY n",
            &[&run_id],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// The most days a project may ask canvases to be kept for: ten years.
pub const MAX_CANVAS_DAYS: i32 = 3650;

/// The canvases deleted in one go by the prune, so a project with a great
/// many does not hold a long lock.
const PRUNE_BATCH: i64 = 500;

/// Who deletes the canvases a project's `canvas_days` has outlived.
pub fn pruner() -> Actor {
    Actor {
        kind: "system".into(),
        id: "canvas-prune".into(),
    }
}

/// A project's setting for how long canvases are kept (RFC 0074 section 16).
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CanvasSettings {
    /// A canvas older than this many days is deleted, with its questions
    /// and answers. Absent keeps a canvas as long as its run.
    #[serde(default)]
    pub canvas_days: Option<i32>,
}

/// A project's setting, the default (keep) when it set none.
pub async fn settings<C: GenericClient>(c: &C, project_id: &str) -> Result<CanvasSettings, Error> {
    let row = c
        .query_opt(
            "SELECT canvas_days FROM agent_runtime.canvas_settings
             WHERE project_id = $1::text::uuid",
            &[&project_id],
        )
        .await?;
    Ok(CanvasSettings {
        canvas_days: row.and_then(|r| r.get(0)),
    })
}

/// Sets a project's setting, recorded as `canvas_settings.set`. The prune
/// acts on it at its next run, so a lower number deletes what it now outlives.
pub async fn set_settings(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    s: &CanvasSettings,
) -> Result<CanvasSettings, Error> {
    if let Some(days) = s.canvas_days
        && !(1..=MAX_CANVAS_DAYS).contains(&days)
    {
        return Err(Error::Invalid(format!(
            "canvas_days is 1 to {MAX_CANVAS_DAYS}, or absent to keep canvases as long as their run"
        )));
    }
    tx.execute(
        "INSERT INTO agent_runtime.canvas_settings (project_id, canvas_days, updated_at)
         VALUES ($1::text::uuid, $2, now())
         ON CONFLICT (project_id) DO UPDATE SET canvas_days = $2, updated_at = now()",
        &[&project_id, &s.canvas_days],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "canvas_settings.set".into(),
            target_kind: "project".into(),
            target_id: project_id.into(),
            data: audit::data(s),
        },
    )
    .await?;
    settings(tx, project_id).await
}

/// What one project lost in one batch of the prune.
#[derive(Default)]
struct Lost {
    canvases: i64,
    answers: i64,
    questions: i64,
    days: i32,
}

/// Deletes every canvas older than its project's `canvas_days`, with its
/// questions and answers (the tables' `ON DELETE CASCADE`), a batch at a
/// time. Each batch is one transaction that also raises the high-water mark
/// of each run it touched and writes `canvas.pruned` for each project, with
/// counts and no words. Answers the number deleted.
pub async fn prune(pool: &Pool) -> Result<u64, Error> {
    let mut conn = pool.get().await?;
    let mut total = 0;
    loop {
        let tx = conn.transaction().await?;
        let batch = prune_batch(&tx).await?;
        tx.commit().await?;
        total += batch;
        // A short batch was the last.
        if batch < PRUNE_BATCH as u64 {
            return Ok(total);
        }
    }
}

async fn prune_batch(tx: &Transaction<'_>) -> Result<u64, Error> {
    let rows = tx
        .query(
            "SELECT c.id::text, c.project_id::text, c.run_id::text, c.n, s.canvas_days,
                    (SELECT count(*) FROM agent_runtime.canvas_answers a WHERE a.canvas_id = c.id),
                    (SELECT count(*) FROM agent_runtime.canvas_questions q WHERE q.canvas_id = c.id)
             FROM agent_runtime.canvases c
             JOIN agent_runtime.canvas_settings s ON s.project_id = c.project_id
             WHERE s.canvas_days IS NOT NULL
               AND c.created_at < now() - make_interval(days => s.canvas_days)
             ORDER BY c.created_at LIMIT $1",
            &[&PRUNE_BATCH],
        )
        .await?;
    if rows.is_empty() {
        return Ok(0);
    }
    let mut ids: Vec<String> = Vec::new();
    // The highest number deleted from each run, and what each project lost.
    let mut runs: BTreeMap<String, i32> = BTreeMap::new();
    let mut lost: BTreeMap<String, Lost> = BTreeMap::new();
    for r in &rows {
        ids.push(r.get(0));
        let (project, run, n): (String, String, i32) = (r.get(1), r.get(2), r.get(3));
        let high = runs.entry(run).or_insert(0);
        *high = (*high).max(n);
        let l = lost.entry(project).or_default();
        l.canvases += 1;
        l.days = r.get(4);
        l.answers += r.get::<_, i64>(5);
        l.questions += r.get::<_, i64>(6);
    }
    tx.execute(
        "DELETE FROM agent_runtime.canvases WHERE id::text = ANY($1)",
        &[&ids],
    )
    .await?;
    for (run, high) in &runs {
        tx.execute(
            "UPDATE agent_runtime.runs SET canvases_pruned = greatest(canvases_pruned, $2)
             WHERE id::text = $1",
            &[run, high],
        )
        .await?;
    }
    for (project, l) in &lost {
        audit::append(
            tx,
            project,
            Entry {
                actor: pruner(),
                action: "canvas.pruned".into(),
                target_kind: "project".into(),
                target_id: project.clone(),
                data: audit::data(&json!({
                    "canvases": l.canvases,
                    "answers": l.answers,
                    "questions": l.questions,
                    "canvas_days": l.days,
                })),
            },
        )
        .await?;
    }
    Ok(ids.len() as u64)
}

/// What `GET /v1/questions` may be narrowed by (RFC 0074 section 15).
#[derive(Default)]
pub struct QuestionFilter {
    /// Asked at or after this time.
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    /// Asked before this time.
    pub until: Option<chrono::DateTime<chrono::Utc>>,
    /// The agent whose run asked.
    pub agent: Option<String>,
    /// `open` or `answered`.
    pub state: Option<String>,
    /// `recommended`, `other` or `declined`: an answered question, by what was chosen.
    pub outcome: Option<String>,
}

/// The figures above the list, for the period and agent asked for whatever
/// the state and outcome.
#[derive(Debug, Serialize, PartialEq)]
pub struct QuestionSummary {
    pub asked: i64,
    pub answered: i64,
    /// Answered with the option the agent recommended.
    pub recommended: i64,
    pub declined: i64,
}

/// One question and its answer, if it has one.
#[derive(Debug, Serialize, PartialEq)]
pub struct QuestionItem {
    pub run_id: String,
    pub agent_id: String,
    pub canvas_id: String,
    /// The canvas's number in its run.
    pub n: i32,
    pub block: String,
    pub kind: String,
    pub question: String,
    pub options: Value,
    pub recommended: Option<String>,
    /// The run had read outside content when it showed the question.
    pub outside: bool,
    #[serde(serialize_with = "crate::time::serialize")]
    pub asked_at: chrono::DateTime<chrono::Utc>,
    /// `recommended`, `other` or `declined`; none while it is open.
    pub outcome: Option<String>,
    /// `{ choice, declined?, note?, answered_by, answered_at }`, or none.
    pub answer: Option<Value>,
}

/// A page of questions, newest first.
pub struct QuestionPage {
    pub questions: Vec<QuestionItem>,
    /// Where the next page starts; none on the last page.
    pub cursor: Option<String>,
    pub summary: QuestionSummary,
}

/// The `FROM` and the filters of the questions' two queries. `$2` to `$6`
/// are the filter's; the project is `$1`.
const QUESTIONS_FROM: &str = "
    FROM agent_runtime.canvas_questions q
    JOIN agent_runtime.canvases c ON c.id = q.canvas_id
    JOIN agent_runtime.runs r ON r.id = c.run_id
    LEFT JOIN agent_runtime.canvas_answers a ON a.canvas_id = q.canvas_id AND a.block = q.block
    WHERE q.project_id = $1::text::uuid
      AND ($2::timestamptz IS NULL OR q.created_at >= $2)
      AND ($3::timestamptz IS NULL OR q.created_at < $3)
      AND ($4::text IS NULL OR r.member_id::text = $4)";

/// SQL for a question's outcome, once it is answered: declined, the
/// recommended option, or another.
const OUTCOME: &str = "CASE
        WHEN a.block IS NULL THEN NULL
        WHEN a.context->>'declined' = 'true' THEN 'declined'
        WHEN a.context->>'choice' = q.recommended THEN 'recommended'
        ELSE 'other' END";

/// The project's questions, newest first, narrowed by `filter`, `limit` at
/// a time from `cursor` (what an earlier page gave).
pub async fn questions<C: GenericClient>(
    c: &C,
    project_id: &str,
    filter: &QuestionFilter,
    limit: i64,
    cursor: Option<&str>,
) -> Result<QuestionPage, Error> {
    if let Some(s) = filter.state.as_deref()
        && !matches!(s, "open" | "answered")
    {
        return Err(Error::Invalid("state is open or answered".into()));
    }
    if let Some(o) = filter.outcome.as_deref()
        && !matches!(o, "recommended" | "other" | "declined")
    {
        return Err(Error::Invalid(
            "outcome is recommended, other or declined".into(),
        ));
    }
    let (at, canvas, block) = match cursor {
        Some(text) => {
            let bad = || Error::Invalid("cursor is one an earlier answer gave".into());
            let mut parts = text.splitn(3, '|');
            let (Some(at), Some(canvas), Some(block)) = (parts.next(), parts.next(), parts.next())
            else {
                return Err(bad());
            };
            let at = chrono::DateTime::parse_from_rfc3339(at)
                .map_err(|_| bad())?
                .with_timezone(&chrono::Utc);
            (Some(at), Some(canvas.to_string()), Some(block.to_string()))
        }
        None => (None, None, None),
    };

    let rows = c
        .query(
            &format!(
                "SELECT q.canvas_id::text, c.n, c.run_id::text, r.member_id::text, q.block, q.kind,
                        q.question, q.options, q.recommended, q.created_at, c.outside,
                        a.context, a.answered_by, a.answered_at, {OUTCOME}
                 {QUESTIONS_FROM}
                   AND ($5::text IS NULL OR ($5 = 'open') = (a.block IS NULL))
                   AND ($6::text IS NULL OR ({OUTCOME}) = $6)
                   AND ($7::timestamptz IS NULL
                        OR (q.created_at, q.canvas_id::text, q.block) < ($7, $8::text, $9::text))
                 ORDER BY q.created_at DESC, q.canvas_id::text DESC, q.block DESC
                 LIMIT $10"
            ),
            &[
                &project_id,
                &filter.since,
                &filter.until,
                &filter.agent,
                &filter.state,
                &filter.outcome,
                &at,
                &canvas,
                &block,
                &(limit + 1),
            ],
        )
        .await?;
    let mut questions: Vec<QuestionItem> = rows
        .iter()
        .map(|r| {
            let context: Option<Value> = r.get(11);
            let answer = context.map(|mut answer| {
                let by: String = r.get(12);
                let when: chrono::DateTime<chrono::Utc> = r.get(13);
                answer["answered_by"] = json!(by);
                answer["answered_at"] = json!(crate::gojson::time(&when));
                answer
            });
            QuestionItem {
                canvas_id: r.get(0),
                n: r.get(1),
                run_id: r.get(2),
                agent_id: r.get(3),
                block: r.get(4),
                kind: r.get(5),
                question: r.get(6),
                options: r.get(7),
                recommended: r.get(8),
                asked_at: r.get(9),
                outside: r.get(10),
                outcome: r.get(14),
                answer,
            }
        })
        .collect();
    // One more than asked for was read, to know whether a page follows.
    let cursor = if questions.len() as i64 > limit {
        questions.truncate(limit as usize);
        questions.last().map(|q| {
            format!(
                "{}|{}|{}",
                q.asked_at
                    .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
                q.canvas_id,
                q.block
            )
        })
    } else {
        None
    };

    let totals = c
        .query_one(
            &format!(
                "SELECT count(*), count(a.block),
                        count(*) FILTER (WHERE {OUTCOME} = 'recommended'),
                        count(*) FILTER (WHERE {OUTCOME} = 'declined')
                 {QUESTIONS_FROM}"
            ),
            &[&project_id, &filter.since, &filter.until, &filter.agent],
        )
        .await?;
    Ok(QuestionPage {
        questions,
        cursor,
        summary: QuestionSummary {
            asked: totals.get(0),
            answered: totals.get(1),
            recommended: totals.get(2),
            declined: totals.get(3),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_decision_and_a_confirm_are_listed_as_questions() {
        let answer = json!({ "blocks": [
            { "component": "Text", "text": "Hello" },
            { "component": "Section", "title": "Ask", "children": [{
                "component": "Decision", "question": "Which database?",
                "options": [{ "id": "pg", "title": "Postgres" }, { "id": "lite", "title": "SQLite" }],
                "recommended": "pg", "why": "It scales."
            }] }
        ] });
        let questions = questions_of(&answer);
        assert_eq!(questions.len(), 1);
        assert_eq!(questions[0].block, "decision_1");
        assert_eq!(questions[0].kind, "decide");
        assert_eq!(questions[0].recommended.as_deref(), Some("pg"));
        assert_eq!(
            questions[0].options[1],
            json!({ "id": "lite", "title": "SQLite" })
        );

        let confirm = json!({ "blocks": [{
            "component": "Confirm", "question": "Ship it?", "recommended": "stop"
        }] });
        let questions = questions_of(&confirm);
        assert_eq!(questions[0].block, "root");
        assert_eq!(questions[0].kind, "confirm");
        assert_eq!(questions[0].options[0]["id"], "proceed");
    }

    #[test]
    fn the_tool_is_the_catalogs_whole_schema() {
        let tool = tool();
        assert_eq!(tool.name, "show");
        assert!(tool.input_schema.get("$id").is_none());
        assert!(tool.input_schema.get("$schema").is_none());
        assert!(tool.input_schema["$defs"]["Decision"].is_object());
        assert!(tool.description.contains("canvas"));
    }
}
