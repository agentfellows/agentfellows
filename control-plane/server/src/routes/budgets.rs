//! Spend and rate limits: budgets, insights over a project's totals and
//! the limits on keys.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::people::{self};
use runtime::{Error, budgets, insights};
use serde::Deserialize;
use serde_json::json;

use super::scheduling::shift_runtime;
use crate::{Answer, Api, Caller};

// Budgets: what the project, a group, a member or a label may spend in a
// UTC day, week or month, checked at pre-flight like every hold.

pub(crate) async fn list_budgets(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("holds:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = budgets::list(&**conn, caller.project_id(), chrono::Utc::now()).await?;
    Ok(Json(json!({ "budgets": list })).into_response())
}

// Insights (RFC 0060): the project's totals by day and agent, for the
// console's Overview and any application's own charts.

#[derive(Deserialize)]
pub(crate) struct InsightsQuery {
    days: Option<i64>,
}

pub(crate) async fn get_insights(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<InsightsQuery>,
) -> Answer {
    caller.needs("runs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let days = q.days.unwrap_or(30);
    let insights = insights::read(&**conn, caller.project_id(), days, chrono::Utc::now()).await?;
    Ok(Json(insights).into_response())
}

/// Sets a budget, replacing the one for the same scope and period.
pub(crate) async fn set_budget(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<budgets::NewBudget>,
) -> Answer {
    caller.needs("holds:write")?;
    // Setup: an admin's, though operators set holds (RFC 0061).
    caller.role(people::Role::Admin, "set budgets")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let budget = budgets::set(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &req,
        chrono::Utc::now(),
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(budget).into_response())
}

pub(crate) async fn remove_budget(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("holds:write")?;
    // Setup: an admin's, though operators set holds (RFC 0061).
    caller.role(people::Role::Admin, "remove budgets")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    budgets::remove(&tx, &caller.actor(), caller.project_id(), &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// Limits: how many of the project's runs at once under one of its keys
// (RFC 0036).

/// The project's limits, with how many runs hold a place in each.
pub(crate) async fn list_limits(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:read")?;
    let rt = shift_runtime(&api)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = runtime::limits::list(&**conn, rt, caller.project_id()).await?;
    Ok(Json(json!({ "limits": list })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetLimit {
    max_concurrent: i32,
}

/// Sets one of the project's limits.
pub(crate) async fn set_limit(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
    Json(req): Json<SetLimit>,
) -> Answer {
    caller.needs("wakes:write")?;
    // Setup: an admin's, though operators set holds (RFC 0061).
    caller.role(people::Role::Admin, "set limits on runs at once")?;
    let rt = shift_runtime(&api)?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let limit = runtime::limits::set(
        &tx,
        rt,
        &caller.actor(),
        caller.project_id(),
        &key,
        req.max_concurrent,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(limit).into_response())
}

/// Removes one of the project's limits.
pub(crate) async fn remove_limit(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
) -> Answer {
    caller.needs("wakes:write")?;
    // Setup: an admin's, though operators set holds (RFC 0061).
    caller.role(people::Role::Admin, "remove limits on runs at once")?;
    let rt = shift_runtime(&api)?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::limits::remove(&tx, rt, &caller.actor(), caller.project_id(), &key).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
