//! The HTTP API, version 1 (RFC 0002). Every route but health needs a
//! namespace key, and everything a route reads or writes is in that key's
//! namespace.

use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, Request, State};
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::Error;
use crate::model::{LimitsUpdate, NewMessage, State as DeliveryState};
use crate::store::Store;

/// The namespace of the key a request carried, put there by `authenticate`.
#[derive(Clone)]
struct Namespace(String);

pub fn router(store: Store) -> Router {
    let authed = Router::new()
        .route("/v1/addresses", get(list_addresses))
        .route("/v1/addresses/{address}", put(put_address))
        .route("/v1/addresses/{address}/inbox", get(list_inbox))
        .route("/v1/addresses/{address}/inbox/fetch", post(fetch))
        .route("/v1/addresses/{address}/inbox/ack", post(ack))
        .route("/v1/channels", get(list_channels))
        .route("/v1/channels/{name}", put(put_channel).get(get_channel))
        .route(
            "/v1/channels/{name}/members/{address}",
            put(add_member).delete(remove_member),
        )
        .route("/v1/threads/{thread}", get(get_thread))
        .route("/v1/limits", get(get_limits).put(set_limits))
        .route("/v1/wakes", get(list_wakes))
        .route("/v1/messages", post(send))
        .route("/v1/messages/{id}", get(get_message))
        .route_layer(middleware::from_fn_with_state(store.clone(), authenticate));
    Router::new()
        .route("/v1/health", get(|| async { Json(json!({ "ok": true })) }))
        .merge(authed)
        .fallback(|| async { ApiError(Error::NotFound("no such route".into())) })
        .with_state(store)
}

/// An error as the API sends it: a status and `{"error": {code, message}}`.
struct ApiError(Error);

impl From<Error> for ApiError {
    fn from(e: Error) -> ApiError {
        ApiError(e)
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = match self.0 {
            Error::Invalid(_) => StatusCode::BAD_REQUEST,
            Error::NotFound(_) => StatusCode::NOT_FOUND,
            Error::NameTaken(_) => StatusCode::CONFLICT,
            Error::UnknownRecipient(_)
            | Error::UnknownSender(_)
            | Error::UnknownReply(_)
            | Error::HopLimit(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Error::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
            Error::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        // A rate limit says when to try again, in the body and in the
        // standard Retry-After header.
        if let Error::RateLimited {
            message,
            retry_after,
        } = &self.0
        {
            let body = json!({ "error": { "code": self.0.code(), "message": message, "retry_after": retry_after } });
            return (
                status,
                [(header::RETRY_AFTER, retry_after.to_string())],
                Json(body),
            )
                .into_response();
        }
        let message = match &self.0 {
            Error::Store(detail) => {
                eprintln!("agent-post: internal error: {detail}");
                "internal error; see the server's log".to_string()
            }
            other => other.to_string(),
        };
        error_response(status, self.0.code(), &message)
    }
}

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        Json(json!({ "error": { "code": code, "message": message } })),
    )
        .into_response()
}

/// Finds the namespace of the request's key, or answers 401.
async fn authenticate(State(store): State<Store>, mut req: Request, next: Next) -> Response {
    let key = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|k| !k.is_empty());
    let namespace = match key {
        Some(key) => store.namespace_for(key).await,
        None => Ok(None),
    };
    match namespace {
        Ok(Some(ns)) => {
            req.extensions_mut().insert(Namespace(ns));
            next.run(req).await
        }
        Ok(None) => error_response(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "a valid key is needed: Authorization: Bearer <key>",
        ),
        Err(e) => ApiError(e).into_response(),
    }
}

/// Reads a JSON body, whatever its content type, refusing unknown fields.
fn decode<T: DeserializeOwned>(body: &Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|e| ApiError(Error::Invalid(format!("request body: {e}"))))
}

async fn list_addresses(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "addresses": store.addresses(&ns).await? })))
}

async fn put_address(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    Path(address): Path<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let created = store.put_address(&ns, &address).await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((
        status,
        Json(json!({ "address": address, "created": created })),
    ))
}

async fn send(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let m: NewMessage = decode(&body)?;
    let (message, duplicate) = store.send(&ns, m).await?;
    let status = if duplicate {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((
        status,
        Json(json!({ "message": message, "duplicate": duplicate })),
    ))
}

async fn get_message(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (message, deliveries) = store.message(&ns, &id).await?;
    Ok(Json(
        json!({ "message": message, "deliveries": deliveries }),
    ))
}

async fn list_channels(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "channels": store.channels(&ns).await? })))
}

async fn put_channel(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    Path(name): Path<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let created = store.put_channel(&ns, &name).await?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(json!({ "channel": name, "created": created }))))
}

async fn get_channel(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "channel": store.channel(&ns, &name).await? })))
}

async fn add_member(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    Path((name, address)): Path<(String, String)>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let added = store.add_member(&ns, &name, &address).await?;
    let status = if added {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(json!({ "added": added }))))
}

async fn remove_member(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    Path((name, address)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let removed = store.remove_member(&ns, &name, &address).await?;
    Ok(Json(json!({ "removed": removed })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitQuery {
    limit: Option<i64>,
}

async fn get_thread(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    Path(thread): Path<String>,
    query: Result<Query<LimitQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    let messages = store.thread(&ns, &thread, limit(q.limit)?).await?;
    Ok(Json(json!({ "thread": thread, "messages": messages })))
}

async fn get_limits(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(json!({ "limits": store.limits(&ns).await? })))
}

async fn set_limits(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let update: LimitsUpdate = decode(&body)?;
    Ok(Json(
        json!({ "limits": store.set_limits(&ns, update).await? }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WakesQuery {
    after: Option<i64>,
    limit: Option<i64>,
}

/// Wakes emitted after the wake `after` (an id), oldest first: poll with
/// the last id seen.
async fn list_wakes(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    query: Result<Query<WakesQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    let wakes = store
        .wakes(&ns, q.after.unwrap_or(0), limit(q.limit)?)
        .await?;
    Ok(Json(json!({ "wakes": wakes })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FetchRequest {
    limit: Option<i64>,
}

async fn fetch(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    Path(address): Path<String>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    // An empty body means the defaults.
    let request: FetchRequest = if body.is_empty() {
        FetchRequest { limit: None }
    } else {
        decode(&body)?
    };
    let limit = limit(request.limit)?;
    Ok(Json(
        json!({ "deliveries": store.fetch(&ns, &address, limit).await? }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InboxQuery {
    state: Option<String>,
    limit: Option<i64>,
}

async fn list_inbox(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    Path(address): Path<String>,
    query: Result<Query<InboxQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    // A malformed query gets the API's own error, not axum's plain text.
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    let states = match q.state.as_deref() {
        None => vec![
            DeliveryState::Delivered,
            DeliveryState::Read,
            DeliveryState::Acknowledged,
        ],
        Some(s) => vec![DeliveryState::parse(s).ok_or_else(|| {
            Error::Invalid(format!("state {s:?}: use delivered, read or acknowledged"))
        })?],
    };
    let limit = limit(q.limit)?;
    Ok(Json(
        json!({ "deliveries": store.inbox(&ns, &address, states, limit).await? }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AckRequest {
    ids: Vec<String>,
}

async fn ack(
    State(store): State<Store>,
    Extension(Namespace(ns)): Extension<Namespace>,
    Path(address): Path<String>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let request: AckRequest = decode(&body)?;
    if request.ids.len() > 500 {
        return Err(Error::Invalid("at most 500 ids at once".into()).into());
    }
    let n = store.ack(&ns, &address, request.ids).await?;
    Ok(Json(json!({ "acknowledged": n })))
}

/// A page size: default 50, at most 500.
fn limit(requested: Option<i64>) -> Result<i64, Error> {
    match requested {
        None => Ok(50),
        Some(n) if (1..=500).contains(&n) => Ok(n),
        Some(n) => Err(Error::Invalid(format!("limit {n}: use 1 to 500"))),
    }
}
