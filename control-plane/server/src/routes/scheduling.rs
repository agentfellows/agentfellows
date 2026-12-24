//! Work over time: waking agents, shifts, schedules, timers, waits,
//! signals, warm sandboxes and the settings that govern them.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::Error;
use serde::Deserialize;
use serde_json::{Value, json};

use super::runs::withhold_value;
use crate::{Answer, Api, ApiError, Caller};

// Wakes: an application asks for an agent to run because something
// happened. agent-shift merges an agent's wakes that arrive together into
// one shift, one at a time, each through the agent's pre-flight.

/// Wakes an agent, recorded as `agent.woken`. Answers whether the wake was
/// new: a key already used wakes nothing more.
pub(crate) async fn wake_agent(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<runtime::wakes::NewWake>,
) -> Answer {
    caller.needs("runs:start")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let new =
        runtime::wakes::wake(&tx, &caller.actor(), caller.project_id(), "api", &req, None).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "woken": new }))).into_response())
}

#[derive(Deserialize)]
pub(crate) struct WakesQuery {
    agent_id: Option<String>,
    limit: Option<i64>,
}

/// The project's latest shifts, newest first (RFC 0008).
pub(crate) async fn list_shifts(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<WakesQuery>,
) -> Answer {
    caller.needs("runs:read")?;
    let rt = shift_runtime(&api)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = runtime::wakes::shifts(
        &**conn,
        rt,
        caller.project_id(),
        q.agent_id.as_deref(),
        q.limit.unwrap_or(20),
    )
    .await?;
    let mut list = list;
    if !caller.reads_content() {
        for s in &mut list {
            withhold_value(s, &["outcome"]);
        }
    }
    Ok(Json(json!({ "shifts": list })).into_response())
}

/// The project's latest wakes, newest first (RFC 0008).
pub(crate) async fn list_wakes(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<WakesQuery>,
) -> Answer {
    caller.needs("runs:read")?;
    let rt = shift_runtime(&api)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = runtime::wakes::wakes(
        &**conn,
        rt,
        caller.project_id(),
        q.agent_id.as_deref(),
        q.limit.unwrap_or(20),
    )
    .await?;
    let mut list = list;
    if !caller.reads_content() {
        for w in &mut list {
            withhold_value(w, &["task", "data"]);
        }
    }
    Ok(Json(json!({ "wakes": list })).into_response())
}

/// The project's warm sandboxes (RFC 0069), newest first.
pub(crate) async fn list_warm_sandboxes(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("runs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = runtime::warm::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "warm_sandboxes": list })).into_response())
}

/// Ends a warm sandbox, recorded as `sandbox.ended`; its sandbox goes
/// soon after. 204, or 409 while a run is going in it.
pub(crate) async fn end_warm_sandbox(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("runs:stop")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::warm::end_by(&tx, &caller.actor(), caller.project_id(), &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// How many warm sandboxes the project holds at once (RFC 0069).
pub(crate) async fn get_warm_settings(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("runs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let settings = runtime::warm::settings(&**conn, caller.project_id()).await?;
    Ok(Json(settings).into_response())
}

/// Sets the project's limit, recorded as `warm_settings.set`; a lower one
/// ends the oldest warm sandboxes over it. `runs:stop`, since it can only
/// end them.
pub(crate) async fn set_warm_settings(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<runtime::warm::WarmSettings>,
) -> Answer {
    caller.needs("runs:stop")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let settings =
        runtime::warm::set_settings(&tx, &caller.actor(), caller.project_id(), &req).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(settings).into_response())
}

/// When woken work may start, and what it may spend (RFC 0006).
pub(crate) async fn get_wake_settings(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let settings = runtime::wake_settings::get(&**conn, caller.project_id()).await?;
    Ok(Json(settings).into_response())
}

pub(crate) async fn set_wake_settings(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<runtime::wake_settings::WakeSettings>,
) -> Answer {
    caller.needs("wakes:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let settings =
        runtime::wake_settings::set(&tx, &caller.actor(), caller.project_id(), &req).await?;
    tx.commit().await.map_err(Error::from)?;
    // Shifts put off under the old settings are asked about under the new
    // ones now. Without the worker there is nothing waiting to ask about.
    if let Some(shifts) = &api.wakes {
        runtime::wakes::recheck(shifts, &**conn, caller.project_id()).await?;
    }
    Ok(Json(settings).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ShiftHook {
    url: String,
}

/// Where the application is asked what a shift that prepares runs.
pub(crate) async fn get_shift_hook(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    match runtime::shift_hook::get(&**conn, caller.project_id()).await? {
        Some(url) => Ok(Json(json!({ "url": url })).into_response()),
        None => Err(Error::NotFound("shift hook".into()).into()),
    }
}

pub(crate) async fn set_shift_hook(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<ShiftHook>,
) -> Answer {
    caller.needs("wakes:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let url = runtime::shift_hook::set(&tx, &caller.actor(), caller.project_id(), &req.url).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "url": url })).into_response())
}

pub(crate) async fn remove_shift_hook(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::shift_hook::remove(&tx, &caller.actor(), caller.project_id()).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub(crate) fn shift_runtime(api: &Api) -> Result<&runtime::wakes::Runtime, ApiError> {
    api.wakes.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "internal",
            "the server's wakes are not running",
        )
    })
}

/// A project's schedules (RFC 0006).
pub(crate) async fn list_schedules(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut list = runtime::schedules::list(&**conn, caller.project_id()).await?;
    // Each one's next time, from the scheduler when it runs here.
    if let Ok(rt) = shift_runtime(&api) {
        list = runtime::schedules::with_next(rt, caller.project_id(), list).await?;
    }
    if !caller.reads_content() {
        for s in &mut list {
            s.wake.task.clear();
            s.wake.data = Value::Null;
        }
    }
    Ok(Json(json!({ "schedules": list })).into_response())
}

pub(crate) async fn get_schedule(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut one = vec![runtime::schedules::get(&**conn, caller.project_id(), &key).await?];
    if let Ok(rt) = shift_runtime(&api) {
        one = runtime::schedules::with_next(rt, caller.project_id(), one).await?;
    }
    if !caller.reads_content() {
        one[0].wake.task.clear();
        one[0].wake.data = Value::Null;
    }
    Ok(Json(&one[0]).into_response())
}

pub(crate) async fn put_schedule(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
    Json(req): Json<runtime::schedules::NewSchedule>,
) -> Answer {
    caller.needs("wakes:write")?;
    let rt = shift_runtime(&api)?;
    let s = runtime::schedules::put(
        &api.pool,
        rt,
        &caller.actor(),
        caller.project_id(),
        &key,
        req,
    )
    .await?;
    // Answered as a read answers it, with its next time.
    let s = runtime::schedules::with_next(rt, caller.project_id(), vec![s]).await?;
    Ok(Json(&s[0]).into_response())
}

pub(crate) async fn remove_schedule(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
) -> Answer {
    caller.needs("wakes:write")?;
    let rt = shift_runtime(&api)?;
    runtime::schedules::remove(&api.pool, rt, &caller.actor(), caller.project_id(), &key).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// A project's timers that have not come yet (RFC 0038).
pub(crate) async fn list_timers(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut list = runtime::timers::list(&**conn, caller.project_id()).await?;
    if !caller.reads_content() {
        for t in &mut list {
            t.wake.task.clear();
            t.wake.data = Value::Null;
        }
    }
    Ok(Json(json!({ "timers": list })).into_response())
}

pub(crate) async fn get_timer(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut t = runtime::timers::get(&**conn, caller.project_id(), &key).await?;
    if !caller.reads_content() {
        t.wake.task.clear();
        t.wake.data = Value::Null;
    }
    Ok(Json(t).into_response())
}

pub(crate) async fn put_timer(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
    Json(req): Json<runtime::timers::NewTimer>,
) -> Answer {
    caller.needs("wakes:write")?;
    let rt = shift_runtime(&api)?;
    let t = runtime::timers::put(
        &api.pool,
        rt,
        &caller.actor(),
        caller.project_id(),
        &key,
        req,
    )
    .await?;
    Ok(Json(t).into_response())
}

pub(crate) async fn remove_timer(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
) -> Answer {
    caller.needs("wakes:write")?;
    let rt = shift_runtime(&api)?;
    runtime::timers::remove(&api.pool, rt, &caller.actor(), caller.project_id(), &key).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// A project's waits and how each stands (RFC 0038).
/// A wait as a viewer reads it: no tasks or data.
fn hide_wait(w: &mut runtime::waits::Wait) {
    w.wait.task.clear();
    w.wait.timeout_task = None;
    w.wait.data = Value::Null;
}

pub(crate) async fn list_waits(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut list = runtime::waits::list(&**conn, caller.project_id()).await?;
    if !caller.reads_content() {
        for w in &mut list {
            hide_wait(w);
        }
    }
    Ok(Json(json!({ "waits": list })).into_response())
}

pub(crate) async fn get_wait(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut w = runtime::waits::get(&**conn, caller.project_id(), &key).await?;
    if !caller.reads_content() {
        hide_wait(&mut w);
    }
    Ok(Json(w).into_response())
}

pub(crate) async fn put_wait(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
    Json(req): Json<runtime::waits::NewWait>,
) -> Answer {
    caller.needs("wakes:write")?;
    let w = runtime::waits::put(&api.pool, &caller.actor(), caller.project_id(), &key, req).await?;
    Ok(Json(w).into_response())
}

pub(crate) async fn remove_wait(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
) -> Answer {
    caller.needs("wakes:write")?;
    runtime::waits::remove(&api.pool, &caller.actor(), caller.project_id(), &key).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// What a signal carries to the agent it wakes.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct SignalBody {
    #[serde(default)]
    data: Value,
}

/// Sends a signal (RFC 0038): the wait on its key wakes its agent, or the
/// signal is kept until a wait on the key begins.
pub(crate) async fn send_signal(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
    body: Option<Json<SignalBody>>,
) -> Answer {
    caller.needs("signals:send")?;
    let data = body.map(|Json(b)| b.data).unwrap_or_default();
    let delivered =
        runtime::waits::signal(&api.pool, &caller.actor(), caller.project_id(), &key, &data)
            .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({ "delivered": delivered })),
    )
        .into_response())
}
