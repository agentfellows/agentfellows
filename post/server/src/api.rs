//! The HTTP API, version 1 (RFC 0002). Every route but health needs a key,
//! and everything a route reads or writes is in that key's namespace. A key
//! for one address (RFC 0004) reaches only that address's mail.

use std::convert::Infallible;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Path, Query, Request, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use futures_util::Stream;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::model::{
    Caller, HookUpdate, LimitsUpdate, Message, NewMessage, NewPost, State as DeliveryState, Wake,
};
use crate::server::App;
use crate::store::PostQuery;
use crate::{Error, hooks, mcp};

pub fn router(app: App) -> Router {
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
        .route("/v1/rooms", get(list_rooms))
        .route("/v1/rooms/{name}", put(put_room).get(get_room))
        .route(
            "/v1/rooms/{name}/members/{address}",
            put(add_room_member).delete(remove_room_member),
        )
        .route("/v1/rooms/{name}/posts", post(post_to_room).get(list_posts))
        .route("/v1/rooms/{name}/read", post(mark_room_read))
        .route("/v1/limits", get(get_limits).put(set_limits))
        .route("/v1/hooks", get(get_hooks).put(set_hooks))
        .route("/v1/hooks/secret", post(rotate_secret))
        .route("/v1/keys", post(create_key).get(list_keys))
        .route("/v1/keys/{id}", axum::routing::delete(revoke_key))
        .route("/v1/usage", get(get_usage))
        .route("/v1/wakes", get(list_wakes))
        .route("/v1/wakes/stream", get(stream_wakes))
        .route("/v1/messages", post(send))
        .route("/v1/messages/{id}", get(get_message))
        .route("/v1/mcp", post(mcp::handle).get(mcp::no_stream))
        .route_layer(middleware::from_fn_with_state(app.clone(), authenticate));
    Router::new()
        .route("/v1/health", get(|| async { Json(json!({ "ok": true })) }))
        .merge(authed)
        // Under /v1, an unknown route is the API's 404; anything else is the
        // console's (RFC 0007).
        .fallback(|uri: Uri| async move {
            if uri.path() == "/v1" || uri.path().starts_with("/v1/") {
                ApiError(Error::NotFound("no such route".into())).into_response()
            } else {
                crate::console::serve(uri).await
            }
        })
        .with_state(app)
}

/// An error as the API sends it: a status and `{"error": {code, message}}`.
pub(crate) struct ApiError(pub(crate) Error);

impl From<Error> for ApiError {
    fn from(e: Error) -> ApiError {
        ApiError(e)
    }
}

/// The HTTP status for each error.
pub(crate) fn status(e: &Error) -> StatusCode {
    match e {
        Error::Invalid(_) => StatusCode::BAD_REQUEST,
        Error::Forbidden(_) | Error::NotAMember(_) => StatusCode::FORBIDDEN,
        Error::NotFound(_) => StatusCode::NOT_FOUND,
        Error::NameTaken(_) => StatusCode::CONFLICT,
        Error::UnknownRecipient(_)
        | Error::UnknownSender(_)
        | Error::UnknownReply(_)
        | Error::HopLimit(_)
        | Error::RefusedByHook(_) => StatusCode::UNPROCESSABLE_ENTITY,
        Error::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
        Error::HookUnavailable(_) => StatusCode::SERVICE_UNAVAILABLE,
        Error::Store(_) => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

/// The text a caller sees: the error's own, except that an internal error's
/// details go to the log only.
pub(crate) fn public_message(e: &Error) -> String {
    match e {
        Error::Store(detail) => {
            eprintln!("agent-post: internal error: {detail}");
            "internal error; see the server's log".to_string()
        }
        other => other.to_string(),
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let status = status(&self.0);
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
        error_response(status, self.0.code(), &public_message(&self.0))
    }
}

fn error_response(status: StatusCode, code: &str, message: &str) -> Response {
    (
        status,
        Json(json!({ "error": { "code": code, "message": message } })),
    )
        .into_response()
}

/// Finds who the request's key is, or answers 401.
async fn authenticate(State(app): State<App>, mut req: Request, next: Next) -> Response {
    let key = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|k| !k.is_empty());
    let caller = match key {
        Some(key) => app.store.caller_for(key).await,
        None => Ok(None),
    };
    match caller {
        Ok(Some(caller)) => {
            req.extensions_mut().insert(caller);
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

/// Refuses a key for one address: the call is for the namespace's keys.
fn namespace_key(caller: &Caller) -> Result<(), Error> {
    match &caller.address {
        None => Ok(()),
        Some(a) => Err(Error::Forbidden(format!(
            "a key for {a:?} cannot do this; it needs a namespace key"
        ))),
    }
}

/// Refuses a key for one address acting for another.
fn own_address(caller: &Caller, address: &str) -> Result<(), Error> {
    match &caller.address {
        Some(a) if a != address => Err(Error::Forbidden(format!(
            "a key for {a:?} cannot act for {address:?}"
        ))),
        _ => Ok(()),
    }
}

/// Reads a JSON body, whatever its content type, refusing unknown fields.
fn decode<T: DeserializeOwned>(body: &Bytes) -> Result<T, ApiError> {
    serde_json::from_slice(body).map_err(|e| ApiError(Error::Invalid(format!("request body: {e}"))))
}

fn created(created: bool) -> StatusCode {
    if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    }
}

/// Sends a message for a caller: its own address only, for a key for one
/// address; the application's hook asked first (RFC 0004), outside any
/// transaction; then the send, which checks everything again and stores it.
/// The MCP server sends through this too.
pub(crate) async fn send_as(
    app: &App,
    caller: &Caller,
    m: NewMessage,
) -> Result<(Message, bool), Error> {
    own_address(caller, &m.sender)?;
    let ns = &caller.namespace;
    if let Some((url, secret)) = app.store.hook_target(ns).await? {
        let (draft, duplicate, recipients) = app.store.try_send(ns, m.clone()).await?;
        if duplicate {
            // A repeat of an accepted key is never refused: it returns the
            // message it repeats, without asking again.
            return Ok((draft, true));
        }
        let envelope = json!({
            "sender": draft.sender, "recipient": draft.recipient, "to_channel": draft.to_channel,
            "thread": draft.thread, "kind": draft.kind, "body": draft.body,
            "in_reply_to": draft.in_reply_to, "labels": draft.labels, "hops": draft.hops,
        });
        hooks::check(&app.http, &url, &secret, &envelope, &recipients).await?;
    }
    app.store.send(ns, m).await
}

/// Posts to a room for a caller: as its own address only, for a key for
/// one address; the hook asked first, as for a send (RFC 0004, RFC 0008).
pub(crate) async fn post_as(
    app: &App,
    caller: &Caller,
    room: &str,
    p: NewPost,
) -> Result<(Message, bool), Error> {
    own_address(caller, &p.sender)?;
    let ns = &caller.namespace;
    // To a key for an address outside the room, the room does not exist:
    // `not_found`, not `not_a_member`, which would say it does.
    if let Some(address) = &caller.address {
        app.store.room(ns, room, Some(address), None).await?;
    }
    if let Some((url, secret)) = app.store.hook_target(ns).await? {
        let (draft, duplicate, recipients) = app.store.try_post(ns, room, p.clone()).await?;
        if duplicate {
            return Ok((draft, true));
        }
        let envelope = json!({
            "sender": draft.sender, "room": room, "thread": draft.thread, "kind": draft.kind,
            "body": draft.body, "in_reply_to": draft.in_reply_to, "labels": draft.labels,
            "hops": draft.hops, "mentions": draft.mentions,
        });
        hooks::check_post(&app.http, &url, &secret, &envelope, &recipients).await?;
    }
    app.store.post(ns, room, p).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReaderQuery {
    #[serde(rename = "as")]
    reader: Option<String>,
}

/// The reader whose unread counts and marks a call is about: a key for one
/// address is always its own; a namespace key names one with `as`.
fn reader(caller: &Caller, asked: Option<String>) -> Option<String> {
    caller.address.clone().or(asked)
}

async fn list_rooms(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    query: Result<Query<ReaderQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    let reader = reader(&caller, q.reader);
    let rooms = app
        .store
        .rooms(
            &caller.namespace,
            caller.address.as_deref(),
            reader.as_deref(),
        )
        .await?;
    Ok(Json(json!({ "rooms": rooms })))
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct RoomRequest {
    topic: Option<String>,
}

async fn put_room(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    namespace_key(&caller)?;
    let request: RoomRequest = if body.is_empty() {
        RoomRequest::default()
    } else {
        decode(&body)?
    };
    let new = app
        .store
        .put_room(&caller.namespace, &name, request.topic)
        .await?;
    Ok((created(new), Json(json!({ "room": name, "created": new }))))
}

async fn get_room(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    query: Result<Query<ReaderQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    let reader = reader(&caller, q.reader);
    let room = app
        .store
        .room(
            &caller.namespace,
            &name,
            caller.address.as_deref(),
            reader.as_deref(),
        )
        .await?;
    Ok(Json(json!({ "room": room })))
}

async fn add_room_member(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((name, address)): Path<(String, String)>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    namespace_key(&caller)?;
    let added = app
        .store
        .add_room_member(&caller.namespace, &name, &address)
        .await?;
    Ok((created(added), Json(json!({ "added": added }))))
}

async fn remove_room_member(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((name, address)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    namespace_key(&caller)?;
    let removed = app
        .store
        .remove_room_member(&caller.namespace, &name, &address)
        .await?;
    Ok(Json(json!({ "removed": removed })))
}

async fn post_to_room(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let p: NewPost = decode(&body)?;
    let (post, duplicate) = post_as(&app, &caller, &name, p).await?;
    let status = if duplicate {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((
        status,
        Json(json!({ "post": post, "duplicate": duplicate })),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PostsQuery {
    after: Option<String>,
    before: Option<String>,
    thread: Option<String>,
    limit: Option<i64>,
}

async fn list_posts(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    query: Result<Query<PostsQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    let page = PostQuery {
        after: q.after,
        before: q.before,
        thread: q.thread,
        limit: limit(q.limit)?,
    };
    let posts = app
        .store
        .posts(&caller.namespace, &name, caller.address.as_deref(), page)
        .await?;
    Ok(Json(json!({ "room": name, "posts": posts })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadRequest {
    #[serde(rename = "as")]
    reader: Option<String>,
    up_to: String,
}

async fn mark_room_read(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    let request: ReadRequest = decode(&body)?;
    if let Some(asked) = &request.reader {
        own_address(&caller, asked)?;
    }
    let reader = reader(&caller, request.reader)
        .ok_or_else(|| Error::Invalid("say whose mark this is: \"as\": an address".into()))?;
    let unread = app
        .store
        .mark_read(&caller.namespace, &name, &reader, &request.up_to)
        .await?;
    Ok(Json(json!({ "unread": unread })))
}

async fn list_addresses(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({ "addresses": app.store.addresses(&caller.namespace).await? }),
    ))
}

async fn put_address(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(address): Path<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    namespace_key(&caller)?;
    let new = app.store.put_address(&caller.namespace, &address).await?;
    Ok((
        created(new),
        Json(json!({ "address": address, "created": new })),
    ))
}

async fn send(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let m: NewMessage = decode(&body)?;
    let (message, duplicate) = send_as(&app, &caller, m).await?;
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
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (message, deliveries) = app
        .store
        .message(&caller.namespace, &id, caller.address.as_deref())
        .await?;
    Ok(Json(
        json!({ "message": message, "deliveries": deliveries }),
    ))
}

async fn list_channels(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({ "channels": app.store.channels(&caller.namespace).await? }),
    ))
}

async fn put_channel(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    namespace_key(&caller)?;
    let new = app.store.put_channel(&caller.namespace, &name).await?;
    Ok((
        created(new),
        Json(json!({ "channel": name, "created": new })),
    ))
}

async fn get_channel(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(name): Path<String>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({ "channel": app.store.channel(&caller.namespace, &name).await? }),
    ))
}

async fn add_member(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((name, address)): Path<(String, String)>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    namespace_key(&caller)?;
    let added = app
        .store
        .add_member(&caller.namespace, &name, &address)
        .await?;
    Ok((created(added), Json(json!({ "added": added }))))
}

async fn remove_member(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path((name, address)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    namespace_key(&caller)?;
    let removed = app
        .store
        .remove_member(&caller.namespace, &name, &address)
        .await?;
    Ok(Json(json!({ "removed": removed })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitQuery {
    limit: Option<i64>,
}

async fn get_thread(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(thread): Path<String>,
    query: Result<Query<LimitQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    let messages = app
        .store
        .thread(
            &caller.namespace,
            &thread,
            limit(q.limit)?,
            caller.address.as_deref(),
        )
        .await?;
    Ok(Json(json!({ "thread": thread, "messages": messages })))
}

async fn get_limits(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Value>, ApiError> {
    Ok(Json(
        json!({ "limits": app.store.limits(&caller.namespace).await? }),
    ))
}

async fn set_limits(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    namespace_key(&caller)?;
    let update: LimitsUpdate = decode(&body)?;
    Ok(Json(
        json!({ "limits": app.store.set_limits(&caller.namespace, update).await? }),
    ))
}

async fn get_hooks(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Value>, ApiError> {
    namespace_key(&caller)?;
    Ok(Json(
        json!({ "hooks": app.store.hooks(&caller.namespace).await? }),
    ))
}

async fn set_hooks(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    namespace_key(&caller)?;
    let update: HookUpdate = decode(&body)?;
    Ok(Json(
        json!({ "hooks": app.store.set_hooks(&caller.namespace, update).await? }),
    ))
}

async fn rotate_secret(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Value>, ApiError> {
    namespace_key(&caller)?;
    Ok(Json(
        json!({ "hooks": app.store.rotate_secret(&caller.namespace).await? }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UsageQuery {
    since: Option<String>,
}

/// What the namespace has used, in all or since a time (ADR 0006).
async fn get_usage(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    query: Result<Query<UsageQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    namespace_key(&caller)?;
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    if let Some(since) = &q.since
        && since.parse::<jiff::Timestamp>().is_err()
    {
        return Err(Error::Invalid(format!("since {since:?}: use an RFC 3339 time")).into());
    }
    // Times are compared as the API writes them, so a given time is
    // rewritten that way first.
    let since = q.since.map(|s| {
        s.parse::<jiff::Timestamp>()
            .map(|t| t.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
            .unwrap_or(s)
    });
    let usage = app.store.usage(&caller.namespace, since.as_deref()).await?;
    Ok(Json(json!({ "usage": usage, "since": since })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyRequest {
    address: String,
    name: Option<String>,
}

/// Makes a key for one address, shown only in this answer.
async fn create_key(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    namespace_key(&caller)?;
    let request: KeyRequest = decode(&body)?;
    let name = request.name.unwrap_or_else(|| request.address.clone());
    let key = app
        .store
        .create_address_key(&caller.namespace, &request.address, &name)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "key": key, "address": request.address })),
    ))
}

/// The namespace's keys, never the keys themselves (ADR 0006).
async fn list_keys(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
) -> Result<Json<Value>, ApiError> {
    namespace_key(&caller)?;
    Ok(Json(
        json!({ "keys": app.store.keys(&caller.namespace).await? }),
    ))
}

/// Revokes a key: every request with it is refused from now on.
async fn revoke_key(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    namespace_key(&caller)?;
    let revoked = app.store.revoke_key(&caller.namespace, &id).await?;
    Ok(Json(json!({ "revoked": revoked })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WakesQuery {
    after: Option<i64>,
    limit: Option<i64>,
}

/// Wakes emitted after the wake `after` (an id), oldest first: poll with
/// the last id seen. A key for one address sees only its own.
async fn list_wakes(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    query: Result<Query<WakesQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    let wakes = app
        .store
        .wakes(
            &caller.namespace,
            caller.address.as_deref(),
            q.after.unwrap_or(0),
            limit(q.limit)?,
        )
        .await?;
    Ok(Json(json!({ "wakes": wakes })))
}

/// The wakes as a server-sent event stream (RFC 0004): first every wake
/// after `Last-Event-ID` (or `?after=`), then each as it is emitted.
async fn stream_wakes(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    headers: HeaderMap,
    query: Result<Query<WakesQuery>, QueryRejection>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    let after = headers
        .get("last-event-id")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<i64>().ok())
        .or(q.after)
        .unwrap_or(0);
    // Subscribe before reading what was missed, so nothing emitted in
    // between is lost; anything seen twice is skipped by its id.
    let live = app.wakes.subscribe();
    let missed = app
        .store
        .wakes(&caller.namespace, caller.address.as_deref(), after, 500)
        .await?;
    let state = WakeStream {
        caller,
        missed: missed.into_iter().collect(),
        live,
        last: after,
    };
    // `unfold` turns a state and a step into a stream: each step yields one
    // event and the state for the next.
    let stream = futures_util::stream::unfold(state, |mut s| async move {
        let wake = s.next().await?;
        s.last = wake.id;
        let event = Event::default()
            .event("wake")
            .id(wake.id.to_string())
            .data(json!({ "type": "wake", "wake": wake }).to_string());
        Some((Ok(event), s))
    });
    Ok(Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

struct WakeStream {
    caller: Caller,
    missed: std::collections::VecDeque<Wake>,
    live: broadcast::Receiver<(String, Wake)>,
    last: i64,
}

impl WakeStream {
    /// The next wake for this caller, or `None` when the server stops.
    async fn next(&mut self) -> Option<Wake> {
        if let Some(wake) = self.missed.pop_front() {
            return Some(wake);
        }
        loop {
            match self.live.recv().await {
                Ok((ns, wake)) => {
                    let mine = ns == self.caller.namespace
                        && self
                            .caller
                            .address
                            .as_ref()
                            .is_none_or(|a| *a == wake.address);
                    if mine && wake.id > self.last {
                        return Some(wake);
                    }
                }
                // Too slow to keep up: the client reconnects with
                // Last-Event-ID and reads what it missed from the store.
                Err(broadcast::error::RecvError::Lagged(_)) => return None,
                Err(broadcast::error::RecvError::Closed) => return None,
            }
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FetchRequest {
    limit: Option<i64>,
}

async fn fetch(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(address): Path<String>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    own_address(&caller, &address)?;
    // An empty body means the defaults.
    let request: FetchRequest = if body.is_empty() {
        FetchRequest { limit: None }
    } else {
        decode(&body)?
    };
    let limit = limit(request.limit)?;
    Ok(Json(
        json!({ "deliveries": app.store.fetch(&caller.namespace, &address, limit).await? }),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InboxQuery {
    state: Option<String>,
    limit: Option<i64>,
}

async fn list_inbox(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(address): Path<String>,
    query: Result<Query<InboxQuery>, QueryRejection>,
) -> Result<Json<Value>, ApiError> {
    own_address(&caller, &address)?;
    // A malformed query gets the API's own error, not axum's plain text.
    let Query(q) = query.map_err(|e| Error::Invalid(e.body_text()))?;
    let states = states(q.state.as_deref())?;
    let limit = limit(q.limit)?;
    Ok(Json(
        json!({ "deliveries": app.store.inbox(&caller.namespace, &address, states, limit).await? }),
    ))
}

/// The delivery states a filter names: one, or all three.
pub(crate) fn states(filter: Option<&str>) -> Result<Vec<DeliveryState>, Error> {
    match filter {
        None => Ok(vec![
            DeliveryState::Delivered,
            DeliveryState::Read,
            DeliveryState::Acknowledged,
        ]),
        Some(s) => Ok(vec![DeliveryState::parse(s).ok_or_else(|| {
            Error::Invalid(format!("state {s:?}: use delivered, read or acknowledged"))
        })?]),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AckRequest {
    ids: Vec<String>,
}

async fn ack(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    Path(address): Path<String>,
    body: Bytes,
) -> Result<Json<Value>, ApiError> {
    own_address(&caller, &address)?;
    let request: AckRequest = decode(&body)?;
    if request.ids.len() > 500 {
        return Err(Error::Invalid("at most 500 ids at once".into()).into());
    }
    let n = app
        .store
        .ack(&caller.namespace, &address, request.ids)
        .await?;
    Ok(Json(json!({ "acknowledged": n })))
}

/// A page size: default 50, at most 500.
pub(crate) fn limit(requested: Option<i64>) -> Result<i64, Error> {
    match requested {
        None => Ok(50),
        Some(n) if (1..=500).contains(&n) => Ok(n),
        Some(n) => Err(Error::Invalid(format!("limit {n}: use 1 to 500"))),
    }
}
