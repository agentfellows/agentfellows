//! The project itself, its API keys and its audit chain: who made which
//! change, and whether the chain still holds.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::IntoResponse;
use runtime::audit::{self};
use runtime::keys::{self};
use runtime::{Error, events};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{Answer, Api, Caller, Once};

pub(crate) async fn project(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("project:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let project = keys::project(&**conn, caller.project_id()).await?;
    Ok(Json(project).into_response())
}

pub(crate) async fn list_keys(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("keys:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let keys = keys::keys(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "keys": keys })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewKeyRequest {
    name: String,
    scopes: Vec<String>,
    /// When it stops working; left out, it never does.
    #[serde(default)]
    expires_at: Option<chrono::DateTime<chrono::Utc>>,
}

pub(crate) async fn create_key(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<NewKeyRequest>,
) -> Answer {
    caller.needs("keys:write")?;
    caller.not_device("make API keys")?;
    caller.fresh("make API keys")?;
    // A key may only give scopes it carries itself.
    for s in &req.scopes {
        caller.needs(s)?;
    }
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let made = keys::create_key_until(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &req.name,
        &req.scopes,
        req.expires_at,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    let body = json!({ "key": made.key, "secret": made.secret });
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

/// Rotates a key: a new one with the same name, scopes and length of life,
/// its secret shown once; the old one works until it is revoked
/// (RFC 0061). Recorded as `key.created` and `key.rotated`.
pub(crate) async fn rotate_key(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("keys:write")?;
    caller.not_device("rotate API keys")?;
    caller.fresh("rotate API keys")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let old = keys::keys(&*tx, caller.project_id())
        .await?
        .into_iter()
        .find(|k| k.id == id)
        .ok_or_else(|| Error::NotFound("key".into()))?;
    // A key may only give scopes it carries itself, as when making one.
    for s in &old.scopes {
        caller.needs(s)?;
    }
    let made = keys::rotate(&tx, &caller.actor(), caller.project_id(), &id).await?;
    tx.commit().await.map_err(Error::from)?;
    let body = json!({ "key": made.key, "secret": made.secret });
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

pub(crate) async fn revoke_key(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("keys:write")?;
    caller.not_device("revoke API keys")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let key = keys::revoke(&tx, &caller.actor(), caller.project_id(), &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(key).into_response())
}

#[derive(Deserialize)]
pub(crate) struct AuditQuery {
    before: Option<i64>,
    limit: Option<i64>,
    /// Words, separated by spaces: each must be in the event's action,
    /// actor, target or data, in any case.
    q: Option<String>,
    /// The parts of the action before its dot, separated by commas: an
    /// event in any of them.
    area: Option<String>,
    /// The kind of the actor in the chain, such as `key` or `person`.
    actor: Option<String>,
    /// Only events from the last this many days.
    days: Option<i64>,
    /// Only events at or after this time (RFC 3339), in place of `days`.
    from: Option<chrono::DateTime<chrono::Utc>>,
    /// Only events before this time (RFC 3339).
    to: Option<chrono::DateTime<chrono::Utc>>,
    /// `false` leaves out the routine: an application's own calls of a
    /// connection's actions and the key uses they cause.
    routine: Option<bool>,
}

/// The span asked for: from `from`, or the last `days` days, until before
/// `to`. `from` and `days` together are refused, as is an empty span.
type Span = (
    Option<chrono::DateTime<chrono::Utc>>,
    Option<chrono::DateTime<chrono::Utc>>,
);
fn span(
    days: Option<i64>,
    from: Option<chrono::DateTime<chrono::Utc>>,
    to: Option<chrono::DateTime<chrono::Utc>>,
) -> Result<Span, Error> {
    if days.is_some() && from.is_some() {
        return Err(Error::Invalid("give days or from, not both".into()));
    }
    let since = match from {
        Some(f) => Some(f),
        None => since_days(days)?,
    };
    if let (Some(s), Some(t)) = (since, to)
        && t <= s
    {
        return Err(Error::Invalid("to is after from".into()));
    }
    Ok((since, to))
}

/// The last this many days, 1 to 3650, as the moment they began.
fn since_days(days: Option<i64>) -> Result<Option<chrono::DateTime<chrono::Utc>>, Error> {
    match days {
        None => Ok(None),
        Some(d) if (1..=3650).contains(&d) => {
            Ok(Some(chrono::Utc::now() - chrono::Duration::days(d)))
        }
        Some(_) => Err(Error::Invalid("days is 1 to 3650".into())),
    }
}

pub(crate) async fn list_audit(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<AuditQuery>,
) -> Answer {
    caller.needs("audit:read")?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let words: Vec<&str> = q.q.as_deref().unwrap_or("").split_whitespace().collect();
    if words.len() > 10 {
        return Err(Error::Invalid("a search has at most 10 words".into()).into());
    }
    let (since, until) = span(q.days, q.from, q.to)?;
    let areas: Vec<String> = q
        .area
        .as_deref()
        .unwrap_or("")
        .split(',')
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_string)
        .collect();
    if areas.len() > 100 {
        return Err(Error::Invalid("a search names at most 100 areas".into()).into());
    }
    let filter = audit::Filter {
        words: words.iter().map(|w| vec![w.to_string()]).collect(),
        areas,
        actor_kind: q.actor.filter(|a| !a.is_empty()),
        since,
        until,
        hide_routine: q.routine == Some(false),
    };
    let conn = api.pool.get().await.map_err(Error::from)?;
    let events = audit::search(
        &**conn,
        caller.project_id(),
        q.before.unwrap_or(0),
        limit,
        &filter,
    )
    .await?;
    let events: Vec<Value> = events.iter().map(events::to_json).collect();
    // A full page may have more before it; a short one is the last.
    let next = if events.len() as i64 == limit {
        events.last().and_then(|e| e["seq"].as_i64())
    } else {
        None
    };
    Ok(Json(json!({ "events": events, "before": next })).into_response())
}

#[derive(Deserialize)]
pub(crate) struct AreasQuery {
    /// Only events from the last this many days.
    days: Option<i64>,
    /// Only events at or after this time (RFC 3339), in place of `days`.
    from: Option<chrono::DateTime<chrono::Utc>>,
    /// Only events before this time (RFC 3339).
    to: Option<chrono::DateTime<chrono::Utc>>,
}

/// The areas of the project's actions with how many events each has, and
/// how many of those are routine.
pub(crate) async fn audit_areas(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<AreasQuery>,
) -> Answer {
    caller.needs("audit:read")?;
    let (since, until) = span(q.days, q.from, q.to)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let areas: Vec<Value> = audit::area_counts_between(&**conn, caller.project_id(), since, until)
        .await?
        .into_iter()
        .map(|a| json!({ "area": a.area, "events": a.events, "routine": a.routine }))
        .collect();
    Ok(Json(json!({ "areas": areas })).into_response())
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RecordEvents {
    events: Vec<runtime::app_events::NewEvent>,
}

/// Records an application's own events in the project's chain, in order
/// and in one transaction. The chain shows the calling key as the actor;
/// the actor the application names is in each event's data as `by`
/// (RFC 0008).
pub(crate) async fn record_events(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Json(req): Json<RecordEvents>,
) -> Answer {
    caller.needs("audit:write")?;
    let once = Once::new(&headers, "POST", &uri, &req);
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let recorded =
        runtime::app_events::record(&tx, &caller.actor(), caller.project_id(), &req.events).await?;
    let events: Vec<Value> = recorded.iter().map(events::to_json).collect();
    let answer = once
        .keep(
            &tx,
            caller.project_id(),
            StatusCode::CREATED,
            &json!({ "events": events }),
        )
        .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(answer)
}

pub(crate) async fn verify_audit(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("audit:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let v = audit::verify(&**conn, caller.project_id()).await?;
    Ok(Json(v).into_response())
}
