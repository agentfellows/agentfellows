//! Escalations: stuck work stepped through a project's policy.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::Error;
use runtime::people::{self};
use serde::Deserialize;
use serde_json::json;

use crate::{Answer, Api, Caller};
use runtime::escalations::{self, Limits, Policies, Stuck};

// Escalations: stuck work, stepped through the project's policy to the
// agents and people who can move it (RFC 0004).

pub(crate) async fn list_escalations(
    State(api): State<Api>,
    caller: Caller,
    Query(f): Query<escalations::Filter>,
) -> Answer {
    caller.needs("escalations:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = escalations::list(&**conn, caller.project_id(), &f).await?;
    Ok(Json(json!({ "escalations": list })).into_response())
}

pub(crate) async fn get_escalation(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("escalations:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    Ok(Json(escalations::get(&**conn, caller.project_id(), &id).await?).into_response())
}

/// Raises one of the application's kinds. One already open for the same
/// kind and subject is answered as it is, `raised` false.
pub(crate) async fn raise_escalation(
    State(api): State<Api>,
    caller: Caller,
    Json(s): Json<Stuck>,
) -> Answer {
    caller.needs("escalations:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let raised = escalations::raise(&tx, &caller.actor(), caller.project_id(), &s).await?;
    let (status, raised, escalation) = match raised {
        Some(e) => (StatusCode::CREATED, true, e),
        None => {
            let filter = escalations::Filter {
                kind: Some(s.kind.trim().to_string()),
                subject_id: Some(s.subject_id.trim().to_string()),
                ..Default::default()
            };
            let open = escalations::list(&*tx, caller.project_id(), &filter)
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| Error::Invalid("the escalation was not raised".into()))?;
            (StatusCode::OK, false, open)
        }
    };
    tx.commit().await.map_err(Error::from)?;
    Ok((
        status,
        Json(json!({ "raised": raised, "escalation": escalation })),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Why {
    why: String,
}

/// The application ends one: the work moved.
pub(crate) async fn end_escalation(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<Why>,
) -> Answer {
    caller.needs("escalations:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let e = escalations::end(&tx, &caller.actor(), caller.project_id(), &id, &req.why).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(e).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct EscalationAnswer {
    answer: String,
}

/// A person answers one: what they did, or why it can stay.
pub(crate) async fn answer_escalation(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<EscalationAnswer>,
) -> Answer {
    let person = caller.person("answer an escalation")?;
    caller.role(people::Role::Operator, "answer an escalation")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let e = escalations::answer(&tx, &person.actor(), &person.project_id, &id, &req.answer).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(e).into_response())
}

/// A person marks one seen, which ends it and clears its notices.
pub(crate) async fn escalation_seen(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    let person = caller.person("mark an escalation seen")?;
    caller.role(people::Role::Operator, "mark an escalation seen")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let why = format!("marked seen by {}", person.name);
    let e = escalations::end(&tx, &person.actor(), &person.project_id, &id, &why).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(e).into_response())
}

pub(crate) async fn get_escalation_policies(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("policy:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let (policies, _) = escalations::settings(&**conn, caller.project_id()).await?;
    Ok(Json(policies).into_response())
}

pub(crate) async fn set_escalation_policies(
    State(api): State<Api>,
    caller: Caller,
    Json(p): Json<Policies>,
) -> Answer {
    caller.needs("policy:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let p = escalations::set_policies(&tx, &caller.actor(), caller.project_id(), &p).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(p).into_response())
}

pub(crate) async fn get_escalation_limits(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("policy:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let (_, limits) = escalations::settings(&**conn, caller.project_id()).await?;
    Ok(Json(limits).into_response())
}

pub(crate) async fn set_escalation_limits(
    State(api): State<Api>,
    caller: Caller,
    Json(l): Json<Limits>,
) -> Answer {
    caller.needs("policy:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let l = escalations::set_limits(&tx, &caller.actor(), caller.project_id(), l).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(l).into_response())
}
