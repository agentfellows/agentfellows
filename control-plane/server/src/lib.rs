//! `fella-server`: an agent system's runtime behind one HTTP API at `/v1`
//! (RFC 0001). This is its first step: the project, the application's API
//! keys with their scopes, and the project's audit chain. `openapi.json`
//! describes every route and is the source the SDKs are made from.
//!
//! Every request but `/v1/health` and the description presents a key as
//! `Authorization: Bearer af_...`. The key decides the project and what may
//! be done; a change made with it is recorded in the audit chain as that
//! key, in the same transaction.
//!
//! Every answer carries an `X-Request-Id`, the client's own when it sent a
//! sensible one, and every request is one JSON line on standard output
//! with that id, so one request can be followed through the log.

use std::time::Instant;

use axum::extract::{FromRequestParts, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use runtime::audit::{self, Actor};
use runtime::keys::{self, Key};
use runtime::{Error, schema};
use serde::Deserialize;
use serde_json::{Value, json};

/// The API's description, OpenAPI 3.1, served at `/v1/openapi.json`.
pub const OPENAPI: &str = include_str!("../openapi.json");

/// What every handler shares. Cloning is cheap: the pool is shared.
#[derive(Clone)]
pub struct Api {
    pub pool: Pool,
}

impl Api {
    /// The server's state on `pool`, after checking its connections find
    /// the server's own audit table: a wrong setting stops here, before an
    /// event is written anywhere else.
    pub async fn new(pool: Pool) -> Result<Api, String> {
        let conn = pool.get().await.map_err(|e| format!("database: {e}"))?;
        schema::check_search_path(&**conn)
            .await
            .map_err(|e| e.to_string())?;
        drop(conn);
        Ok(Api { pool })
    }
}

/// A pool of connections to `url` that find the server's tables first:
/// the `audit` and `keys` modules name their tables without a schema.
pub fn pool(url: &str) -> Result<Pool, String> {
    let mut cfg: tokio_postgres::Config = url.parse().map_err(|e| format!("database URL: {e}"))?;
    cfg.options(format!("-c search_path={}", schema::SEARCH_PATH));
    let manager = Manager::from_config(
        cfg,
        tokio_postgres::NoTls,
        ManagerConfig {
            recycling_method: RecyclingMethod::Fast,
        },
    );
    Pool::builder(manager)
        .max_size(16)
        .build()
        .map_err(|e| format!("connection pool: {e}"))
}

/// The routes. Each route is in `openapi.json`, and a test keeps them the
/// same.
pub fn router(api: Api) -> Router {
    Router::new()
        .route("/v1/health", get(health))
        .route("/v1/openapi.json", get(openapi))
        .route("/v1/project", get(project))
        .route("/v1/keys", get(list_keys).post(create_key))
        .route("/v1/keys/{id}", delete(revoke_key))
        .route("/v1/audit", get(list_audit))
        .route("/v1/audit/verify", get(verify_audit))
        .layer(middleware::from_fn(request_id))
        .with_state(api)
}

/// The id a request is known by: the client's `X-Request-Id` when it is up
/// to 64 letters, digits, `-` and `_`, otherwise a new one.
fn request_id_of(req: &Request) -> String {
    let given = req
        .headers()
        .get("x-request-id")
        .and_then(|v| v.to_str().ok())
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 64
                && v.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        });
    match given {
        Some(id) => id.to_string(),
        None => {
            let mut bytes = [0u8; 12];
            // An id that only has to be unlikely to repeat: on the rare
            // failure of the system's randomness, the time serves.
            if getrandom::fill(&mut bytes).is_err() {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                bytes.copy_from_slice(&nanos.to_le_bytes()[..12]);
            }
            format!("req_{}", audit::hex(&bytes))
        }
    }
}

/// Gives every request an id, answers with it, and logs one JSON line per
/// request. A middleware is a function axum runs around every handler;
/// `next.run` is the handler.
async fn request_id(mut req: Request, next: Next) -> Response {
    let id = request_id_of(&req);
    let method = req.method().to_string();
    let path = req.uri().path().to_string();
    req.extensions_mut().insert(RequestId(id.clone()));
    let started = Instant::now();
    let mut resp = next.run(req).await;
    if let Ok(value) = HeaderValue::from_str(&id) {
        resp.headers_mut().insert("x-request-id", value);
    }
    let line = json!({
        "time": runtime::gojson::time(&chrono_now()),
        "request_id": id,
        "method": method,
        "path": path,
        "status": resp.status().as_u16(),
        "ms": started.elapsed().as_millis() as u64,
    });
    println!("{line}");
    resp
}

/// The request's id, for handlers and errors that log.
#[derive(Clone)]
pub struct RequestId(pub String);

fn chrono_now() -> chrono::DateTime<chrono::Utc> {
    chrono::Utc::now()
}

/// An error as the API answers it: a status, a code a program can match,
/// and a sentence a person can read.
pub struct ApiError {
    status: StatusCode,
    code: &'static str,
    message: String,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> ApiError {
        ApiError {
            status,
            code,
            message: message.into(),
        }
    }
}

/// Lets `?` turn the runtime's error into its HTTP answer. A failure of the
/// server itself is logged, and the answer says only that it happened.
impl From<Error> for ApiError {
    fn from(e: Error) -> ApiError {
        let (status, code) = match &e {
            Error::Invalid(_) => (StatusCode::BAD_REQUEST, "invalid"),
            Error::Exists(_) => (StatusCode::CONFLICT, "conflict"),
            Error::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            _ => {
                eprintln!("fella-server: {e}");
                return ApiError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "internal",
                    "something went wrong; see the server's log",
                );
            }
        };
        ApiError::new(status, code, e.to_string())
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let body = json!({ "error": { "code": self.code, "message": self.message } });
        (self.status, Json(body)).into_response()
    }
}

type Answer = Result<Response, ApiError>;

/// The key a request presents. A handler that takes a `Caller` runs only
/// for a valid key; implementing `FromRequestParts` is how axum lets a
/// handler ask for something read from the request before its body.
pub struct Caller(pub Key);

impl Caller {
    /// Refuses unless the key carries `scope`.
    fn needs(&self, scope: &str) -> Result<(), ApiError> {
        if self.0.allows(scope) {
            Ok(())
        } else {
            Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                format!("this key does not carry the scope {scope}"),
            ))
        }
    }

    /// Who did a change, in the audit chain: this key.
    fn actor(&self) -> Actor {
        Actor {
            kind: "key".into(),
            id: self.0.id.clone(),
        }
    }
}

impl FromRequestParts<Api> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, api: &Api) -> Result<Caller, ApiError> {
        let unauthenticated =
            |why: &str| ApiError::new(StatusCode::UNAUTHORIZED, "unauthenticated", why.to_string());
        let header = parts
            .headers
            .get(axum::http::header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| unauthenticated("send an API key as Authorization: Bearer af_..."))?;
        let secret = header
            .strip_prefix("Bearer ")
            .ok_or_else(|| unauthenticated("the Authorization header is Bearer and a key"))?;
        let conn = api.pool.get().await.map_err(Error::from)?;
        match keys::verify(&**conn, secret.trim()).await? {
            Some(key) => Ok(Caller(key)),
            None => Err(unauthenticated("this key is not valid, or was revoked")),
        }
    }
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

async fn openapi() -> Response {
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        OPENAPI,
    )
        .into_response()
}

async fn project(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("project:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let project = keys::project(&**conn, &caller.0.project_id).await?;
    Ok(Json(project).into_response())
}

async fn list_keys(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("keys:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let keys = keys::keys(&**conn, &caller.0.project_id).await?;
    Ok(Json(json!({ "keys": keys })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewKeyRequest {
    name: String,
    scopes: Vec<String>,
}

async fn create_key(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<NewKeyRequest>,
) -> Answer {
    caller.needs("keys:write")?;
    // A key may only give scopes it carries itself.
    for s in &req.scopes {
        caller.needs(s)?;
    }
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let made = keys::create_key(
        &tx,
        &caller.actor(),
        &caller.0.project_id,
        &req.name,
        &req.scopes,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    let body = json!({ "key": made.key, "secret": made.secret });
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

async fn revoke_key(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("keys:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let key = keys::revoke(&tx, &caller.actor(), &caller.0.project_id, &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(key).into_response())
}

#[derive(Deserialize)]
struct Page {
    before: Option<i64>,
    limit: Option<i64>,
}

async fn list_audit(State(api): State<Api>, caller: Caller, Query(page): Query<Page>) -> Answer {
    caller.needs("audit:read")?;
    let limit = page.limit.unwrap_or(50).clamp(1, 200);
    let conn = api.pool.get().await.map_err(Error::from)?;
    let events = audit::list(
        &**conn,
        &caller.0.project_id,
        page.before.unwrap_or(0),
        limit,
    )
    .await?;
    let events: Vec<Value> = events
        .iter()
        .map(|e| {
            json!({
                "seq": e.seq,
                "occurred_at": runtime::gojson::time(&e.occurred_at),
                "actor": e.actor,
                "action": e.action,
                "target_kind": e.target_kind,
                "target_id": e.target_id,
                "data": serde_json::from_str::<Value>(&e.data).unwrap_or(Value::Null),
                "hash": e.hash_hex(),
            })
        })
        .collect();
    // A full page may have more before it; a short one is the last.
    let next = if events.len() as i64 == limit {
        events.last().and_then(|e| e["seq"].as_i64())
    } else {
        None
    };
    Ok(Json(json!({ "events": events, "before": next })).into_response())
}

async fn verify_audit(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("audit:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let v = audit::verify(&**conn, &caller.0.project_id).await?;
    Ok(Json(v).into_response())
}
