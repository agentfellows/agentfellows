//! Events told to an application: the event webhook, connection event
//! subscriptions and the hooks that receive them.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use runtime::{Error, connection_events, events};
use serde::Deserialize;
use serde_json::json;

use crate::{Answer, Api, ApiError, Caller};

/// Subscribes to a kind of event on a connection (RFC 0028): 201 for a
/// new subscription, 200 for one that already existed. A webhook's address
/// is in the answer once.
pub(crate) async fn subscribe_events(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(req): Json<connection_events::NewSubscription>,
) -> Answer {
    caller.needs("connection_events:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let made =
        connection_events::subscribe(&tx, &caller.actor(), caller.project_id(), &name, req).await?;
    tx.commit().await.map_err(Error::from)?;
    let status = if made.created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(made)).into_response())
}

pub(crate) async fn list_event_subscriptions(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    caller.needs("connection_events:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let found = connection_events::subscriptions(&**conn, caller.project_id(), &name).await?;
    Ok(Json(json!({ "subscriptions": found })).into_response())
}

pub(crate) async fn unsubscribe_events(
    State(api): State<Api>,
    caller: Caller,
    Path((name, id)): Path<(String, String)>,
) -> Answer {
    caller.needs("connection_events:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    connection_events::unsubscribe(&tx, &caller.actor(), caller.project_id(), &name, &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
pub(crate) struct EventsQuery {
    /// The cursor to read after; none reads from the start.
    #[serde(default)]
    after: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}

/// A connection's events after a cursor, oldest first.
pub(crate) async fn connection_events_page(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Query(q): Query<EventsQuery>,
) -> Answer {
    caller.needs("connection_events:read")?;
    let after = match q.after.as_deref() {
        None | Some("") => 0,
        Some(c) => c
            .parse::<i64>()
            .map_err(|_| Error::Invalid("after is a cursor an earlier answer gave".into()))?,
    };
    let conn = api.pool.get().await.map_err(Error::from)?;
    // A connection that does not exist is not found, rather than empty.
    runtime::connectors::connection(&**conn, caller.project_id(), &name).await?;
    let page = connection_events::events(
        &**conn,
        caller.project_id(),
        &name,
        after,
        q.kind.as_deref(),
        q.limit.unwrap_or(100),
    )
    .await?;
    Ok(Json(page).into_response())
}

/// A post to a webhook address. The address is the secret, so a wrong one
/// is only "not found".
pub(crate) async fn receive_hook(
    State(api): State<Api>,
    Path(secret): Path<String>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Answer {
    let content_type = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("text/plain");
    match connection_events::receive(&api.pool, &secret, content_type, &body).await {
        Ok(()) => Ok(StatusCode::ACCEPTED.into_response()),
        // 401, not 404: the address is a secret, and a wrong one is
        // refused as a wrong key is.
        Err(Error::NotFound(_)) => Err(ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "this webhook address is not valid, or its subscription ended".to_string(),
        )),
        Err(e) => Err(e.into()),
    }
}

/// Where the project's events are delivered; not found when nowhere.
pub(crate) async fn get_event_endpoint(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("events:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    match events::get(&**conn, caller.project_id()).await? {
        Some(e) => Ok(Json(e).into_response()),
        None => Err(Error::NotFound("event endpoint".into()).into()),
    }
}

pub(crate) async fn set_event_endpoint(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<events::NewEndpoint>,
) -> Answer {
    caller.needs("events:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let e = events::set(&tx, &caller.actor(), caller.project_id(), req).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(e).into_response())
}

pub(crate) async fn remove_event_endpoint(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("events:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    events::remove(&tx, &caller.actor(), caller.project_id()).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
