//! Notices to people: their feed, sending, acknowledging and settings.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::Error;
use serde::Deserialize;
use serde_json::json;

use crate::{Answer, Api, Caller};

// Notices: what the project's people are told, on each person's own feed,
// read by the application, which shows them as it likes (RFC 0004).

#[derive(Deserialize)]
pub(crate) struct FeedQuery {
    /// The last message read; none answers only the cursor.
    after: Option<i64>,
    /// Seconds to wait for a message when there is none yet, up to 30.
    wait: Option<u64>,
}

/// A person's own feed: their session only.
pub(crate) async fn notice_feed(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<FeedQuery>,
) -> Answer {
    let person = caller.person("read a person's notices")?;
    let wait = std::time::Duration::from_secs(q.wait.unwrap_or(0));
    let (messages, cursor) = runtime::notices::feed(
        &api.pool,
        api.notices_sent.clone(),
        &person.id,
        q.after,
        wait,
    )
    .await?;
    Ok(Json(json!({ "messages": messages, "cursor": cursor })).into_response())
}

pub(crate) async fn notice_seen(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<i64>,
) -> Answer {
    let person = caller.person("mark a person's notices seen")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let new = runtime::notices::mark_seen(&tx, person, id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "seen": true, "was_new": new })).into_response())
}

/// The application tells its people of something of its own (RFC 0007).
pub(crate) async fn send_notice(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<runtime::notices::NewNotice>,
) -> Answer {
    caller.needs("notifications:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let ids = runtime::notices::send(&tx, &caller.actor(), caller.project_id(), &req).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::CREATED, Json(json!({ "notifications": ids }))).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AcknowledgeNotices {
    key: String,
}

pub(crate) async fn acknowledge_notices(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<AcknowledgeNotices>,
) -> Answer {
    caller.needs("notifications:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let count =
        runtime::notices::acknowledge_key(&tx, &caller.actor(), caller.project_id(), &req.key)
            .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "acknowledged": count })).into_response())
}

#[derive(Deserialize)]
pub(crate) struct NoticesQuery {
    before: Option<i64>,
    limit: Option<i64>,
}

/// A person's own notices, with how many are unseen.
pub(crate) async fn list_notices(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<NoticesQuery>,
) -> Answer {
    let person = caller.person("read a person's notices")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = runtime::notices::list(&**conn, &person.id, q.before, q.limit).await?;
    Ok(Json(list).into_response())
}

pub(crate) async fn get_notice_settings(State(api): State<Api>, caller: Caller) -> Answer {
    let person = caller.person("read a person's notice settings")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let settings = runtime::notices::settings(&**conn, &person.id).await?;
    Ok(Json(settings).into_response())
}

pub(crate) async fn set_notice_settings(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<runtime::notices::Settings>,
) -> Answer {
    let person = caller.person("set a person's notice settings")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let settings = runtime::notices::set_settings(&tx, person, &req).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(settings).into_response())
}
