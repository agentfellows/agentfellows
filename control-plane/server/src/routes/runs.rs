//! Runs: asking for one, its inputs, content, memory and events, and the
//! holds that stop new ones.

use std::sync::atomic::Ordering;

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::IntoResponse;
use runtime::runs::{self, NewHold};
use runtime::{Error, gateway, memory};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Answer, Api, ApiError, Caller, Once};

// Runs and holds (RFC 0001, step 3).

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RunRequest {
    agent_id: String,
    task: String,
    /// Labels for budgets and lists, such as `story:42`.
    #[serde(default)]
    labels: Vec<String>,
    /// A compute tier in place of the agent's own model.
    #[serde(default)]
    tier: Option<i16>,
    /// The most this run may spend.
    #[serde(default)]
    budget_usd: Option<f64>,
    /// Files given with the task (RFC 0022), each `{"upload": "<id>"}`.
    #[serde(default)]
    inputs: Vec<RunInput>,
    /// The piece of the agent's work it belongs to, such as `chat:42`
    /// (RFC 0035): runs on one lane run one at a time. None: a lane of
    /// its own.
    #[serde(default)]
    lane: Option<String>,
    /// How urgent its lane is when places are short: higher first.
    #[serde(default)]
    priority: Option<i16>,
    /// How long this run may go, in minutes, 1 to 240, in place of its
    /// agent's time limit (RFC 0039).
    #[serde(default)]
    run_minutes: Option<i64>,
    /// The run that starts this one (RFC 0041): the child carries its
    /// labels, is stopped with it and wakes its agent when it ends.
    #[serde(default)]
    parent_run_id: Option<String>,
    /// The tools it may call, of its agent's, in place of all of them
    /// (RFC 0043).
    #[serde(default)]
    tools: Option<Vec<String>>,
    /// The skills it is given, of its agent's (RFC 0043).
    #[serde(default)]
    skills: Option<Vec<String>>,
    /// Its own model, served by one of the project's profiles, in place
    /// of its agent's or a tier's (RFC 0048).
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    profile_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RunInput {
    upload: String,
}

/// Asks for a run: queued for its session, or ended as refused with the
/// first hold's sentence. Either way the run is recorded and answered.
pub(crate) async fn request_run(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Json(req): Json<RunRequest>,
) -> Answer {
    caller.needs("runs:start")?;
    let once = Once::new(&headers, "POST", &uri, &req);
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let run = runs::request(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &req.agent_id,
        &req.task,
        &req.labels,
        &runs::Limits {
            tier: req.tier,
            budget_usd: req.budget_usd,
            run_minutes: req.run_minutes,
            tools: req.tools.clone(),
            skills: req.skills.clone(),
            model: req.model.clone(),
            profile_id: req.profile_id.clone(),
        },
        &req.inputs
            .iter()
            .map(|i| i.upload.clone())
            .collect::<Vec<_>>(),
        req.parent_run_id.as_deref(),
    )
    .await?;
    // Queued behind its lane and its limits (RFC 0035), and answered as it
    // now is.
    runtime::wakes::queue(&tx, &run, req.lane.as_deref(), req.priority).await?;
    let run = runs::get(&*tx, caller.project_id(), &run.id).await?;
    let answer = once
        .keep(&tx, caller.project_id(), StatusCode::CREATED, &run)
        .await?;
    tx.commit().await.map_err(Error::from)?;
    api.counters.runs_requested.fetch_add(1, Ordering::Relaxed);
    if run.outcome.as_deref() == Some(runtime::runs::outcome::BLOCKED) {
        api.counters.runs_blocked.fetch_add(1, Ordering::Relaxed);
    }
    Ok(answer)
}

/// The answer for a missing or wrong inputs token, the same whichever
/// part of the run it was asked for.
fn refused_inputs_token() -> ApiError {
    ApiError::new(
        StatusCode::UNAUTHORIZED,
        "unauthenticated",
        "this is not the run's inputs token".to_string(),
    )
}

/// The bearer token a session fetches its run's inputs and skills with.
fn inputs_token(headers: &HeaderMap) -> Result<&str, ApiError> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
        .ok_or_else(refused_inputs_token)
}

/// A run's `n`th input, for its session to fetch before its sandbox
/// starts (RFC 0022): only with the run's own inputs token, and only while
/// the run is running.
pub(crate) async fn run_input(
    State(api): State<Api>,
    Path((id, n)): Path<(String, usize)>,
    headers: HeaderMap,
) -> Answer {
    let token = inputs_token(&headers)?;
    let (project_id, upload) = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        let row = conn
            .query_opt(
                "SELECT project_id::text FROM agent_runtime.runs
                 WHERE id::text = $1 AND inputs_token_hash = $2 AND status = 'running'",
                &[&id, &runtime::gateway::token_hash(token)],
            )
            .await
            .map_err(Error::from)?
            .ok_or_else(refused_inputs_token)?;
        let project_id: String = row.get(0);
        let given = runtime::uploads::of_run(&**conn, &id).await?;
        let upload = given
            .into_iter()
            .nth(n)
            .ok_or_else(|| Error::NotFound(format!("input {n} of run {id}")))?;
        (project_id, upload)
    };
    let bytes = runtime::uploads::input_bytes(&api.pool, &api.broker, &project_id, &upload).await?;
    Ok((
        [(axum::http::header::CONTENT_TYPE, upload.kind.clone())],
        bytes,
    )
        .into_response())
}

/// A run's `n`th skill file, for its session to fetch before its sandbox
/// starts (RFC 0040): with the same token as its inputs, only while the
/// run is running.
pub(crate) async fn run_skill(
    State(api): State<Api>,
    Path((id, n)): Path<(String, usize)>,
    headers: HeaderMap,
) -> Answer {
    let token = inputs_token(&headers)?;
    let missing = || Error::NotFound(format!("skill file {n} of run {id}"));
    // Postgres counts an array's places from 1.
    let place = i32::try_from(n)
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or_else(missing)?;
    let (project_id, stored) = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        let row = conn
            .query_opt(
                "SELECT project_id::text, skill_files[$3::int] FROM agent_runtime.runs
                 WHERE id::text = $1 AND inputs_token_hash = $2 AND status = 'running'",
                &[&id, &runtime::gateway::token_hash(token), &place],
            )
            .await
            .map_err(Error::from)?
            .ok_or_else(refused_inputs_token)?;
        let stored: Option<String> = row.get(1);
        let stored = stored.ok_or_else(missing)?;
        (row.get::<_, String>(0), stored)
    };
    let bytes = runtime::skills::bytes(&api.pool, Some(&api.broker), &project_id, &stored).await?;
    Ok((
        [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
        bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
pub(crate) struct RunsQuery {
    agent_id: Option<String>,
    label: Option<String>,
    /// `queued`, `running` or `ended`.
    status: Option<String>,
    /// The children of this run (RFC 0041).
    parent_run_id: Option<String>,
    limit: Option<i64>,
}

pub(crate) async fn list_runs(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<RunsQuery>,
) -> Answer {
    caller.needs("runs:read")?;
    if let Some(s) = q.status.as_deref()
        && !matches!(s, "queued" | "running" | "ended")
    {
        return Err(Error::Invalid("status is queued, running or ended".into()).into());
    }
    let conn = api.pool.get().await.map_err(Error::from)?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let mut list = runs::list_where(
        &**conn,
        caller.project_id(),
        q.agent_id.as_deref(),
        q.label.as_deref(),
        q.status.as_deref(),
        q.parent_run_id.as_deref(),
        limit,
    )
    .await?;
    if let Some(rt) = &api.wakes {
        runtime::limits::waiting(rt, &mut list).await?;
    }
    if !caller.reads_content() {
        list.iter_mut().for_each(withhold);
    }
    Ok(Json(json!({ "runs": list })).into_response())
}

pub(crate) async fn get_run(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("runs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut run = runs::get(&**conn, caller.project_id(), &id).await?;
    if let Some(rt) = &api.wakes {
        runtime::limits::waiting(rt, std::slice::from_mut(&mut run)).await?;
    }
    if !caller.reads_content() {
        withhold(&mut run);
    }
    Ok(Json(run).into_response())
}

/// A run as a viewer reads it: its task and answer, which may hold what
/// customers wrote, left empty (RFC 0061).
fn withhold(run: &mut runs::Run) {
    run.task.clear();
    run.answer.clear();
}

/// What a viewer is not shown of scheduled work (RFC 0061): the tasks it
/// asks for and the application's data, which may hold what customers
/// wrote, as a run's task may.
pub(crate) fn withhold_value(v: &mut Value, fields: &[&str]) {
    for f in fields {
        if let Some(slot) = v.get_mut(*f) {
            *slot = match slot {
                Value::String(_) => Value::String(String::new()),
                _ => Value::Null,
            };
        }
    }
}

/// Refuses a viewer what holds a run's words: its prompt, output and
/// session (RFC 0061).
fn reads_run_content(caller: &Caller) -> Result<(), ApiError> {
    if caller.reads_content() {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "your role, viewer, does not read runs' words: ask an admin".to_string(),
        ))
    }
}

pub(crate) async fn stop_run(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("runs:stop")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let run = runs::stop(&tx, &caller.actor(), caller.project_id(), &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(run).into_response())
}

/// Imports a run that ended elsewhere, with its ledger entries and tool
/// calls: 201 when new, 200 with the run kept when its id was imported
/// before.
pub(crate) async fn import_run(
    State(api): State<Api>,
    caller: Caller,
    Json(past): Json<runtime::imports::PastRun>,
) -> Answer {
    caller.needs("runs:import")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let done = runtime::imports::run(&tx, &caller.actor(), caller.project_id(), &past).await?;
    tx.commit().await.map_err(Error::from)?;
    let status = if done.new {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(done.run)).into_response())
}

/// Imports a record an agent kept elsewhere, written when it was: 201
/// when new, 200 with the record already there.
pub(crate) async fn import_memory(
    State(api): State<Api>,
    caller: Caller,
    Json(past): Json<memory::PastRecord>,
) -> Answer {
    caller.needs("memory:import")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let (record, created) = memory::import(&tx, &caller.actor(), caller.project_id(), past).await?;
    tx.commit().await.map_err(Error::from)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(record)).into_response())
}

pub(crate) async fn list_holds(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("holds:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = runs::holds(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "holds": list })).into_response())
}

/// Sets a hold. The kill switch, `stop_all`, also stops every run not yet
/// ended, in the same transaction.
pub(crate) async fn set_hold(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<NewHold>,
) -> Answer {
    caller.needs("holds:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let hold = runs::set_hold(&tx, &caller.actor(), caller.project_id(), req).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::CREATED, Json(hold)).into_response())
}

/// Clears a hold. Resuming every agent from the kill switch needs a
/// person's sign-in from the last minutes (RFC 0061): setting it does not,
/// since stopping is the safe way and must be quick.
pub(crate) async fn clear_hold(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("holds:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let kill_switch = runs::holds(&**conn, caller.project_id())
        .await?
        .iter()
        .any(|h| h.id == id && h.kind == "stop_all");
    if kill_switch {
        caller.fresh("resume every agent")?;
    }
    let tx = conn.transaction().await.map_err(Error::from)?;
    runs::clear_hold(&tx, &caller.actor(), caller.project_id(), &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// What a run was given from its agent's memory; not found when it was
/// given no pack.
pub(crate) async fn run_memory(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let run = runs::get(&**conn, caller.project_id(), &id).await?;
    match memory::given(&**conn, &api.pool, &run).await? {
        Some(given) => Ok(Json(given).into_response()),
        None => Err(Error::NotFound("a memory pack for this run".into()).into()),
    }
}

/// The commands a run's agent ran or tried, with what decided each (RFC
/// 0066). What they printed is a run's content: a viewer reads the
/// commands without it.
pub(crate) async fn run_commands(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("runs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let run = runs::get(&**conn, caller.project_id(), &id).await?;
    let mut commands = gateway::commands(&**conn, caller.project_id(), &run.id).await?;
    if !caller.reads_content() {
        for c in &mut commands {
            c.output = None;
        }
    }
    Ok(Json(json!({ "commands": commands })).into_response())
}

/// The prompt a run's session was started with, exactly as it was given.
pub(crate) async fn run_prompt(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    match runs::prompt(&**conn, caller.project_id(), &id).await? {
        Some(prompt) => Ok(Json(json!({ "prompt": prompt })).into_response()),
        None => Err(
            Error::NotFound("a prompt for this run: it has not started a session".into()).into(),
        ),
    }
}

#[derive(Deserialize)]
pub(crate) struct After {
    #[serde(default)]
    after: i64,
}

/// A run's session events after `after`: what its page follows live.
pub(crate) async fn run_events(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Query(q): Query<After>,
) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let run = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runs::get(&**conn, caller.project_id(), &id).await?
    };
    let page = runtime::sessions::events(&api.pool, &api.keys, &run, q.after.max(0)).await?;
    Ok(Json(page).into_response())
}

/// What a run's harness printed, as plain text.
#[derive(Deserialize)]
pub(crate) struct AgUiQuery {
    /// How many of the run's events the client has: the answer waits
    /// until there are more, or the run ends, or `wait` runs out.
    #[serde(default)]
    known: usize,
    /// Seconds to wait for a new event, up to 30.
    #[serde(default)]
    wait: Option<u64>,
}

/// A run as AG-UI events (RFC 0015): the list so far, each under a key
/// that never changes, and whether the run has ended. Asked with how many
/// the client has, it waits for more.
pub(crate) async fn run_ag_ui(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Query(q): Query<AgUiQuery>,
) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let until =
        std::time::Instant::now() + std::time::Duration::from_secs(q.wait.unwrap_or(0).min(30));
    loop {
        let run = {
            let conn = api.pool.get().await.map_err(Error::from)?;
            runs::get(&**conn, caller.project_id(), &id).await?
        };
        // The harness's text; a session that cannot be read yet has none.
        let output = runtime::sessions::output(&api.pool, &api.keys, &run)
            .await
            .unwrap_or_default();
        let events = {
            let conn = api.pool.get().await.map_err(Error::from)?;
            runtime::agui::events(&**conn, &run, &output).await?
        };
        let ended = run.status == "ended";
        if ended || events.len() > q.known || std::time::Instant::now() >= until {
            return Ok(Json(json!({ "events": events, "ended": ended })).into_response());
        }
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    }
}

/// The canvases a run's agent showed (RFC 0074), each with the answers
/// people gave to its questions. They hold the run's words, so a viewer's
/// session does not read them.
pub(crate) async fn run_canvases(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let run = runs::get(&**conn, caller.project_id(), &id).await?;
    let canvases = runtime::canvases::of_run(&**conn, &run.id).await?;
    Ok(Json(json!({ "canvases": canvases })).into_response())
}

/// One canvas of a run, by its number.
pub(crate) async fn run_canvas(
    State(api): State<Api>,
    caller: Caller,
    Path((id, n)): Path<(String, i32)>,
) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let run = runs::get(&**conn, caller.project_id(), &id).await?;
    let canvas = runtime::canvases::get(&**conn, &run.id, n).await?;
    Ok(Json(canvas).into_response())
}

#[derive(Deserialize)]
pub(crate) struct QuestionsQuery {
    /// Asked at or after this time (RFC 3339).
    since: Option<String>,
    /// Asked before this time (RFC 3339).
    until: Option<String>,
    agent: Option<String>,
    /// `open` or `answered`.
    state: Option<String>,
    /// `recommended`, `other` or `declined`.
    outcome: Option<String>,
    limit: Option<i64>,
    cursor: Option<String>,
}

/// Reads a time a caller gave, as RFC 3339.
fn time_of(
    name: &str,
    text: Option<&str>,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, ApiError> {
    text.map(|t| {
        chrono::DateTime::parse_from_rfc3339(t)
            .map(|at| at.with_timezone(&chrono::Utc))
            .map_err(|_| {
                Error::Invalid(format!("{name} is a time such as 2026-12-01T00:00:00Z")).into()
            })
    })
    .transpose()
}

/// The project's questions across runs, newest first, with their answers
/// and three figures for the period (RFC 0074 section 15). They hold the
/// runs' words, so a viewer's session does not read them.
pub(crate) async fn list_questions(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<QuestionsQuery>,
) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let filter = runtime::canvases::QuestionFilter {
        since: time_of("since", q.since.as_deref())?,
        until: time_of("until", q.until.as_deref())?,
        agent: q.agent,
        state: q.state,
        outcome: q.outcome,
    };
    let conn = api.pool.get().await.map_err(Error::from)?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let page = runtime::canvases::questions(
        &**conn,
        caller.project_id(),
        &filter,
        limit,
        q.cursor.as_deref(),
    )
    .await?;
    Ok(Json(json!({
        "questions": page.questions,
        "summary": page.summary,
        "cursor": page.cursor,
    }))
    .into_response())
}

/// How long canvases are kept (RFC 0074 section 16).
pub(crate) async fn get_canvas_settings(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("runs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let settings = runtime::canvases::settings(&**conn, caller.project_id()).await?;
    Ok(Json(settings).into_response())
}

/// Sets how long canvases are kept, recorded as `canvas_settings.set`. It
/// deletes what it outlives, so it needs `policy:write`, which an admin
/// holds and an operator does not.
pub(crate) async fn set_canvas_settings(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<runtime::canvases::CanvasSettings>,
) -> Answer {
    caller.needs("policy:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let settings =
        runtime::canvases::set_settings(&tx, &caller.actor(), caller.project_id(), &req).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(settings).into_response())
}

/// A person's answer to a question on a run's canvas (RFC 0074 section 8).
/// The body is what the drawer's `canvas-action` event carries as its
/// context. A choice is not an approval: any key with `runs:answer`, or a
/// person's session, may make one, and it releases nothing.
pub(crate) async fn answer_canvas(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Path((id, n, block)): Path<(String, i32, String)>,
    Json(body): Json<Value>,
) -> Answer {
    caller.needs("runs:answer")?;
    // The body is a choice and maybe a note of 1,000 characters.
    if body.to_string().len() > 4 * 1024 {
        return Err(Error::Invalid("an answer is at most 4 KB".into()).into());
    }
    let once = Once::new(&headers, "PUT", &uri, &body);
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let said = runtime::canvases::answer(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &id,
        n,
        &block,
        &body,
    )
    .await;
    // A refusal drops the transaction, which undoes whatever it began.
    let replied = match said {
        Ok(replied) => replied,
        Err(refused) => return Err(refused_answer(refused)),
    };
    let mut reply = json!({
        "status": "answered",
        "answer": replied.context,
    });
    reply["woken"] = json!(replied.woken);
    if replied.already {
        reply["already"] = json!(true);
    }
    let answered = once
        .keep(&tx, caller.project_id(), StatusCode::OK, &reply)
        .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(answered)
}

/// The answer to a choice that was refused: a code the page can act on.
/// A choice the canvas did not offer is 422, and one not shaped as a
/// choice is 400.
fn refused_answer(refused: runtime::canvases::Refused) -> ApiError {
    use runtime::canvas::ChoiceErrorCode;
    use runtime::canvases::Refused;
    match refused {
        Refused::Choice(e) => {
            let status = if e.code == ChoiceErrorCode::BadAction {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::UNPROCESSABLE_ENTITY
            };
            ApiError::new(status, e.code.as_str(), e.message)
        }
        Refused::AlreadyAnswered(first) => ApiError::with_answer(
            StatusCode::CONFLICT,
            "already_answered",
            "this question was answered already: a person cannot change an answer, \
             and the agent may ask again in a new canvas",
            first,
        ),
        Refused::Stopped => ApiError::new(
            StatusCode::CONFLICT,
            "stopped",
            "this run was stopped, so its canvas is closed",
        ),
        Refused::Failed(e) => e.into(),
    }
}

pub(crate) async fn run_output(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let run = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runs::get(&**conn, caller.project_id(), &id).await?
    };
    let text = runtime::sessions::output(&api.pool, &api.keys, &run).await?;
    Ok((
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; charset=utf-8",
        )],
        text,
    )
        .into_response())
}
