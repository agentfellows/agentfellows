//! `fella-server`: an agent system's runtime behind one HTTP API at `/v1`
//! (RFC 0001). This is its first step: the project, the application's API
//! keys with their scopes, and the project's audit chain. `openapi.json`
//! describes every route and is the source the SDKs are made from.
//!
//! Every request but `/v1/health` and the description presents a key as
//! `Authorization: Bearer af_...`. The key decides the project and what may
//! be done; a change made with it is recorded in the audit chain as that
//! key.

use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get};
use axum::{Json, Router};
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use runtime::audit::{self, Actor};
use runtime::keys::{Key, Store};
use runtime::{Error, schema};
use serde::Deserialize;
use serde_json::{Value, json};

/// The API's description, OpenAPI 3.1, served at `/v1/openapi.json`.
pub const OPENAPI: &str = include_str!("../openapi.json");

/// What every handler shares. Cloning is cheap: the pool is shared.
#[derive(Clone)]
pub struct Api {
    pub pool: Pool,
    pub keys: Store,
}

impl Api {
    pub fn new(pool: Pool) -> Api {
        Api {
            keys: Store::new(pool.clone()),
            pool,
        }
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
        .with_state(api)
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
        match api.keys.verify(secret.trim()).await? {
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
    let project = api
        .keys
        .projects()
        .await?
        .into_iter()
        .find(|p| p.id == caller.0.project_id)
        .ok_or(Error::NotFound("project".into()))?;
    Ok(Json(project).into_response())
}

async fn list_keys(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("keys:read")?;
    let keys = api.keys.keys(&caller.0.project_id).await?;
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
    let made = api
        .keys
        .create_key(
            &caller.actor(),
            &caller.0.project_id,
            &req.name,
            &req.scopes,
        )
        .await?;
    let body = json!({ "key": made.key, "secret": made.secret });
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

async fn revoke_key(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("keys:write")?;
    let key = api
        .keys
        .revoke(&caller.actor(), &caller.0.project_id, &id)
        .await?;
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
