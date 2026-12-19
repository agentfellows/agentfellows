//! `fella-server`: an agent system's runtime behind one HTTP API at `/v1`
//! (RFC 0001). This is its first step: the project, the application's API
//! keys with their scopes, the people who sign in with passkeys, and the
//! project's audit chain. `openapi.json` describes every route and is the
//! source the SDKs are made from.
//!
//! A request presents an application's key, `Authorization: Bearer af_...`,
//! or a person's session, `Bearer fs_...`. A key may do what its scopes
//! allow; a person may do everything in their project, and later decides
//! what a key alone never may. A change is recorded in the audit chain as
//! the key or the person that made it, in the same transaction. Health,
//! the description and the passkey ceremonies need neither: an invite or a
//! passkey is their proof.
//!
//! Every answer carries an `X-Request-Id`, the client's own when it sent a
//! sensible one, and every request is one JSON line on standard output
//! with that id, so one request can be followed through the log.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::time::Instant;

use axum::extract::{FromRequestParts, MatchedPath, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use runtime::agents::{self, Settings, Tool};
use runtime::audit::{self, Actor};
use runtime::idempotency::{self, Kept};
use runtime::keys::{self, Key};
use runtime::org::{self, GradeInput, GroupInput, Place, RoleInput};
use runtime::people::{self, Person};
use runtime::profiles::{self, KeyLookup, Profile};
use runtime::runs::{self, NewHold};
use runtime::tiers::{self, Tier};
use runtime::{
    Error, budgets, connection_events, events, gateway, insights, memory, proposals, schema,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub mod broker;
mod console;
mod mcp;
pub mod passkeys;
mod place;
mod rate;
pub mod relay;
pub use passkeys::{Passkeys, Purpose, Registering};
mod worker;
pub use worker::run_worker;

/// Starts agent-herald's worker beside the API, after setting the server's
/// rules if none are set: it routes notices and puts them on people's
/// feeds. Answers what changes as it sends each one.
pub async fn run_notices(pool: &Pool) -> Result<tokio::sync::watch::Receiver<i64>, String> {
    let conn = pool.get().await.map_err(|e| format!("database: {e}"))?;
    runtime::notices::ensure_rules(&**conn)
        .await
        .map_err(|e| e.to_string())?;
    drop(conn);
    // A notice always names its recipient here; the default is never used.
    let worker = agent_herald::Worker::new(pool.clone(), agent_herald::Config::new("nobody"));
    worker.check().await.map_err(|e| e.to_string())?;
    let sent = worker.sent();
    tokio::spawn(async move {
        if let Err(e) = worker.run().await {
            eprintln!("fella-server: notices: {e}");
        }
    });
    Ok(sent)
}

/// The API's description, OpenAPI 3.1, served at `/v1/openapi.json`.
pub const OPENAPI: &str = include_str!("../openapi.json");

/// What every handler shares. Cloning is cheap: both are shared.
#[derive(Clone)]
pub struct Api {
    pub pool: Pool,
    pub passkeys: Arc<Passkeys>,
    /// Where people's pages are, `FELLA_ORIGIN`: the address a sign-in
    /// link opens, whatever address the admin who made it is at.
    pub origin: String,
    pub counters: Arc<Counters>,
    /// How often each caller asks.
    rate: Arc<rate::Rate>,
    /// Where the keys of agent-workspace's services are read, by the name
    /// each provider profile gives.
    pub keys: KeyLookup,
    /// The tool service's address as agent-workspace reaches it, which
    /// calls `/mcp` under it: `serve` sets it to `/v1/tools` where the
    /// server listens.
    pub tools_url: String,
    /// The way to the addresses a project names, such as its webhook
    /// tools': public ones, and at first the private one at `origin`.
    pub http: runtime::outbound::Outbound,
    /// The way to `fella-broker`, which does connector actions and keeps
    /// the keys; by default at `FELLA_BROKER_SOCKET` or
    /// `~/.fella/broker/broker.sock`.
    pub broker: runtime::broker::Client,
    /// Changes as agent-herald's worker sends each notice, so a person's
    /// feed request waiting for one is answered at once; `None` before the
    /// worker runs, when the feed asks every second.
    pub notices_sent: Option<tokio::sync::watch::Receiver<i64>>,
    /// agent-shift's runtime, which keeps the schedules; `None` before its
    /// worker runs, when schedules cannot be set and shifts and
    /// wakes cannot be listed.
    pub wakes: Option<runtime::wakes::Runtime>,
    /// Rooms where people and agents talk (RFC 0021), agent-post's store
    /// in the schema `agent_post`; `None` until `serve` opens it, when
    /// the rooms' routes answer that rooms are not open.
    pub post: Option<agent_post::store::Store>,
    /// Where each project's plugins are kept (RFC 0053): `serve` sets
    /// `FELLA_PLUGINS_DIR`, or `~/.fella/plugins`; a temporary folder
    /// otherwise.
    pub plugins: runtime::plugins::Home,
    /// Where a service's API description is looked up by its domain
    /// (RFC 0070, section 1): `serve` sets APIs.guru's directory, or
    /// `FELLA_APIS_GURU_URL`'s, or none with `off`; none otherwise.
    pub directory: Option<agent_armory::directory::Directory>,
    /// Whether `/` serves the console (RFC 0060): on unless `serve` reads
    /// `FELLA_CONSOLE=off`.
    pub console: bool,
}

/// What the server has answered since it started, for `/v1/metrics`.
#[derive(Default)]
pub struct Counters {
    pub requests: AtomicU64,
    /// Answers in the 4xx range: refused requests.
    pub refused: AtomicU64,
    /// Answers in the 5xx range: the server's own failures.
    pub failed: AtomicU64,
    /// Answers replayed from an idempotency key.
    pub replayed: AtomicU64,
    /// Runs asked for, and of them those a hold refused.
    pub runs_requested: AtomicU64,
    pub runs_blocked: AtomicU64,
    /// When each worker last finished a turn, in seconds since the Unix
    /// epoch; 0 until it has, which is how `/v1/health/parts` tells a
    /// worker that was never started from one that stopped.
    pub run_worker_beat: AtomicI64,
    pub events_beat: AtomicI64,
    pub escalations_beat: AtomicI64,
}

impl Counters {
    /// Notes that a worker has just finished a turn.
    pub fn beat(which: &AtomicI64) {
        which.store(chrono::Utc::now().timestamp(), Ordering::Relaxed);
    }
}

impl Api {
    /// The server's state on `pool`, with passkeys for pages at `origin`,
    /// after checking its connections find the server's own audit table: a
    /// wrong setting stops here, before an event is written anywhere else.
    pub async fn new(pool: Pool, origin: &str, keys: KeyLookup) -> Result<Api, String> {
        let passkeys = Arc::new(Passkeys::new(origin)?);
        let conn = pool.get().await.map_err(|e| format!("database: {e}"))?;
        schema::check_search_path(&**conn)
            .await
            .map_err(|e| e.to_string())?;
        drop(conn);
        Ok(Api {
            pool,
            passkeys,
            origin: origin.trim_end_matches('/').to_string(),
            counters: Arc::new(Counters::default()),
            rate: Arc::default(),
            keys,
            tools_url: format!("{}/v1/tools", origin.trim_end_matches('/')),
            http: runtime::outbound::Outbound::new(origin)?,
            broker: runtime::broker::Client::new(runtime::broker::default_socket()?)?,
            notices_sent: None,
            wakes: None,
            post: None,
            plugins: runtime::plugins::Home::temporary(),
            directory: None,
            console: true,
        })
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
        .route("/v1/health/parts", get(health_parts))
        .route("/v1/openapi.json", get(openapi))
        // Where a service sends a person back after they approve (RFC
        // 0013): no session comes with them, and the broker matches the
        // answer to a sign-in a person began.
        .route("/v1/oauth/callback", get(oauth_callback))
        .route("/v1/connections/{name}/sign-in", post(sign_in))
        .route("/v1/connections/{name}/make", post(make_connection))
        .route("/v1/sign-in-apps", get(list_sign_in_apps))
        .route(
            "/v1/mcp-servers",
            get(list_mcp_servers).post(add_mcp_server),
        )
        .route("/v1/mcp-servers/{name}", delete(remove_mcp_server))
        .route("/v1/mcp-programs", post(add_mcp_program))
        .route("/v1/mcp-servers/{name}/sign-in", post(sign_in_mcp_server))
        .route(
            "/v1/mcp-servers/{name}/secrets/{header}",
            put(put_mcp_secret),
        )
        .route(
            "/v1/mcp-servers/{name}/tools/refresh",
            post(refresh_mcp_tools),
        )
        .route(
            "/v1/sign-in-apps/{provider}/{source}",
            put(set_sign_in_app).delete(remove_sign_in_app),
        )
        .route("/v1/metrics", get(metrics))
        .route("/v1/project", get(project))
        .route(
            "/v1/project/notes",
            get(project_notes).put(set_project_notes),
        )
        .route("/v1/keys", get(list_keys).post(create_key))
        .route("/v1/keys/{id}", delete(revoke_key))
        .route("/v1/keys/{id}/rotate", post(rotate_key))
        .route("/v1/audit", get(list_audit))
        .route("/v1/audit/verify", get(verify_audit))
        .route("/v1/audit/areas", get(audit_areas))
        .route("/v1/audit/events", post(record_events))
        .route("/v1/people", get(list_people).post(invite_person))
        .route("/v1/people/{id}", delete(remove_person))
        .route("/v1/people/{id}/role", put(set_person_role))
        .route("/v1/people/{id}/sign-in-link", post(make_sign_in_link))
        .route("/v1/me", get(get_me))
        .route("/v1/passkeys/register/start", post(start_registration))
        .route("/v1/passkeys/register/finish", post(finish_registration))
        .route("/v1/passkeys/sign-in/start", post(start_sign_in))
        .route("/v1/passkeys/sign-in/finish", post(finish_sign_in))
        .route("/v1/sign-out", post(sign_out))
        .route("/v1/sessions", get(list_sessions).post(issue_session))
        .route("/v1/sessions/{id}", delete(end_session))
        .route("/v1/passkeys", get(list_passkeys))
        .route("/v1/passkeys/{id}", delete(remove_passkey))
        .route("/v1/passkeys/add/start", post(start_adding_passkey))
        .route("/v1/passkeys/add/finish", post(finish_adding_passkey))
        .route("/v1/recovery-codes", post(new_recovery_codes))
        .route("/v1/recovery-codes/sign-in", post(recover))
        .route("/v1/grades", get(list_grades).post(create_grade))
        .route("/v1/grades/{id}", put(replace_grade))
        .route("/v1/roles", get(list_roles).post(create_role))
        .route("/v1/roles/{id}", put(replace_role))
        .route("/v1/groups", get(list_groups).post(create_group))
        .route("/v1/groups/{id}", put(replace_group))
        .route("/v1/members", get(list_members).post(add_member))
        .route("/v1/members/{id}", put(move_member))
        .route("/v1/members/{id}/status", put(set_member_status))
        .route("/v1/tools", get(list_tools).post(add_tool))
        .route("/v1/tools/{name}", put(replace_tool).delete(remove_tool))
        .route("/v1/tools/{name}/decide-with", put(raise_decide_with))
        .route("/v1/tools/{name}/decide-with/start", post(start_lowering))
        .route("/v1/tools/{name}/decide-with/finish", post(finish_lowering))
        .route("/v1/confirm/start", post(start_confirm))
        .route("/v1/confirm/finish", post(finish_confirm))
        .route("/v1/profiles", get(list_profiles).post(create_profile))
        .route("/v1/profiles/{id}", put(change_profile))
        .route("/v1/tiers", get(list_tiers))
        .route("/v1/tiers/{tier}", put(set_tier))
        .route("/v1/plugins", get(list_plugins))
        .route("/v1/plugins/plans", post(plan_plugin))
        .route("/v1/plugins/plans/{id}/apply", post(apply_plugin))
        .route("/v1/plugins/{name}", get(get_plugin))
        .route("/v1/plugins/{name}/scan", get(scan_plugin))
        .route("/v1/skills", get(list_skills))
        .route("/v1/skills/{name}/file", get(skill_file))
        .route(
            "/v1/skills/{name}",
            get(get_skill)
                .put(save_skill)
                .delete(remove_skill)
                .layer(axum::extract::DefaultBodyLimit::max(SKILL_REQUEST_BYTES)),
        )
        .route("/v1/agents/{id}", get(get_agent))
        .route("/v1/agents/{id}/settings", put(revise_agent))
        .route("/v1/agents/{id}/revisions", get(agent_revisions))
        .route("/v1/agents/{id}/restore", post(restore_agent))
        .route(
            "/v1/agents/{id}/knowledge-areas",
            get(agent_knowledge_areas).put(set_agent_knowledge_areas),
        )
        .route(
            "/v1/knowledge",
            get(knowledge_store).put(set_knowledge_place),
        )
        .route("/v1/knowledge/rebuild", post(rebuild_knowledge))
        .route("/v1/files", get(list_files))
        .route("/v1/files/folders", post(make_file_folder))
        .route(
            "/v1/files/upload",
            post(upload_to_folder).layer(axum::extract::DefaultBodyLimit::max(
                runtime::broker::FILE_BYTES + 1,
            )),
        )
        .route("/v1/files/text", get(file_text).put(save_file_text))
        .route("/v1/files/versions", get(file_versions))
        .route("/v1/files/restore", post(restore_file))
        .route("/v1/files/move", post(move_file))
        .route("/v1/files/sharing", get(file_sharing))
        .route("/v1/files/shares", put(share_files))
        .route("/v1/files/restricted", put(restrict_files))
        .route("/v1/agents/{id}/files", get(agent_files))
        .route(
            "/v1/agents/{id}/uploads",
            post(upload_for_agent).layer(axum::extract::DefaultBodyLimit::max(
                runtime::broker::FILE_BYTES + 1,
            )),
        )
        .route(
            "/v1/agents/{id}/core-notes",
            get(agent_core_notes).put(set_agent_core_notes),
        )
        .route("/v1/runs", get(list_runs).post(request_run))
        .route("/v1/runs/{id}", get(get_run))
        .route("/v1/runs/{id}/stop", post(stop_run))
        .route("/v1/runs/{id}/memory", get(run_memory))
        .route("/v1/runs/{id}/commands", get(run_commands))
        .route("/v1/runs/{id}/prompt", get(run_prompt))
        .route("/v1/runs/{id}/events", get(run_events))
        .route("/v1/runs/{id}/output", get(run_output))
        .route("/v1/runs/{id}/ag-ui", get(run_ag_ui))
        .route("/v1/runs/{id}/inputs/{n}", get(run_input))
        .route("/v1/runs/{id}/skills/{n}", get(run_skill))
        .route("/v1/imports/runs", post(import_run))
        .route("/v1/imports/memory", post(import_memory))
        .route("/v1/holds", get(list_holds).post(set_hold))
        .route("/v1/holds/{id}", delete(clear_hold))
        .route("/v1/budgets", get(list_budgets).put(set_budget))
        .route("/v1/insights", get(get_insights))
        .route("/v1/budgets/{id}", delete(remove_budget))
        .route("/v1/wakes", get(list_wakes).post(wake_agent))
        .route("/v1/limits", get(list_limits))
        .route("/v1/limits/{key}", put(set_limit).delete(remove_limit))
        .route("/v1/shifts", get(list_shifts))
        .route(
            "/v1/wake-settings",
            get(get_wake_settings).put(set_wake_settings),
        )
        .route("/v1/warm-sandboxes", get(list_warm_sandboxes))
        .route(
            "/v1/warm-sandboxes/settings",
            get(get_warm_settings).put(set_warm_settings),
        )
        .route("/v1/warm-sandboxes/{id}", delete(end_warm_sandbox))
        .route(
            "/v1/shift-hook",
            get(get_shift_hook)
                .put(set_shift_hook)
                .delete(remove_shift_hook),
        )
        .route("/v1/schedules", get(list_schedules))
        .route(
            "/v1/schedules/{key}",
            get(get_schedule).put(put_schedule).delete(remove_schedule),
        )
        .route("/v1/timers", get(list_timers))
        .route(
            "/v1/timers/{key}",
            get(get_timer).put(put_timer).delete(remove_timer),
        )
        .route("/v1/waits", get(list_waits))
        .route(
            "/v1/waits/{key}",
            get(get_wait).put(put_wait).delete(remove_wait),
        )
        .route("/v1/signals/{key}", post(send_signal))
        .route(
            "/v1/escalations",
            get(list_escalations).post(raise_escalation),
        )
        .route("/v1/escalations/{id}", get(get_escalation))
        .route("/v1/escalations/{id}/end", post(end_escalation))
        .route("/v1/escalations/{id}/answer", post(answer_escalation))
        .route("/v1/escalations/{id}/seen", post(escalation_seen))
        .route(
            "/v1/escalation-policies",
            get(get_escalation_policies).put(set_escalation_policies),
        )
        .route(
            "/v1/escalation-limits",
            get(get_escalation_limits).put(set_escalation_limits),
        )
        .route(
            "/v1/memory/settings",
            get(get_memory_settings).put(set_memory_settings),
        )
        .route("/v1/memory/shared", get(list_shared_memory))
        .route("/v1/memory/shared/{record}", delete(forget_shared_memory))
        .route(
            "/v1/agents/{id}/memory",
            get(list_agent_memory).post(write_agent_memory),
        )
        .route("/v1/agents/{id}/memory/export", get(export_agent_memory))
        .route("/v1/agents/{id}/memory/import", post(import_agent_memory))
        .route(
            "/v1/agents/{id}/memory/{record}",
            get(get_agent_memory).delete(forget_agent_memory),
        )
        .route(
            "/v1/agents/{id}/memory/{record}/trust",
            post(relabel_agent_memory),
        )
        .route(
            "/v1/agents/{id}/memory/{record}/promote",
            post(promote_agent_memory),
        )
        .route("/v1/notifications", get(list_notices).post(send_notice))
        .route("/v1/notifications/acknowledge", post(acknowledge_notices))
        .route(
            "/v1/notifications/settings",
            get(get_notice_settings).put(set_notice_settings),
        )
        .route("/v1/notifications/feed", get(notice_feed))
        .route("/v1/rooms", get(list_rooms).post(open_room))
        .route("/v1/rooms/{id}", get(get_room))
        .route("/v1/rooms/{id}/lead", put(set_room_lead))
        .route("/v1/rooms/{id}/members", post(add_room_agent))
        .route("/v1/rooms/{id}/members/{agent}", delete(remove_room_agent))
        .route("/v1/rooms/{id}/posts", get(room_posts).post(say_in_room))
        .route("/v1/briefs", get(list_briefs).post(open_brief))
        .route("/v1/briefs/{id}", get(get_brief))
        .route(
            "/v1/briefs/{id}/entries",
            get(brief_entries).post(say_on_brief),
        )
        .route("/v1/briefs/{id}/decide", post(decide_brief))
        .route("/v1/briefs/{id}/stop", post(stop_brief))
        .route("/v1/notifications/{id}/seen", post(notice_seen))
        .route("/v1/policy", get(get_policy).put(set_policy))
        .route("/v1/policy/commands", get(get_command_rules))
        .route("/v1/settings", get(get_settings).put(check_settings))
        .route("/v1/settings/start", post(start_settings))
        .route("/v1/settings/finish", post(finish_settings))
        .route("/v1/webhook-secret", post(new_webhook_secret))
        .route(
            "/v1/event-endpoint",
            get(get_event_endpoint)
                .put(set_event_endpoint)
                .delete(remove_event_endpoint),
        )
        .route("/v1/approvals", get(list_proposals))
        .route("/v1/approvals/{id}", get(get_proposal))
        .route("/v1/approvals/{id}/decide", post(decide_proposal))
        .route("/v1/approvals/{id}/decide/start", post(start_decision))
        .route("/v1/approvals/{id}/decide/finish", post(finish_decision))
        .route("/v1/connectors", get(list_connectors))
        .route(
            "/v1/project-connectors",
            get(list_project_connectors).post(add_project_connector),
        )
        .route(
            "/v1/project-connectors/draft",
            post(draft_project_connector)
                .layer(axum::extract::DefaultBodyLimit::max(DRAFT_REQUEST_BYTES)),
        )
        .route(
            "/v1/project-connectors/{name}",
            get(get_project_connector)
                .put(save_project_connector)
                .delete(remove_project_connector),
        )
        .route(
            "/v1/project-connectors/{name}/approve",
            post(approve_project_connector),
        )
        .route(
            "/v1/connections",
            get(list_connections).post(add_connection),
        )
        .route("/v1/connections/{name}", delete(remove_connection))
        .route(
            "/v1/connections/{name}/limits",
            get(connection_limits).put(set_connection_limits),
        )
        .route(
            "/v1/connections/{name}/application-actions",
            put(set_application_actions),
        )
        .route("/v1/connections/{name}/calls", post(call_connection))
        .route(
            "/v1/connections/{name}/event-subscriptions",
            get(list_event_subscriptions).post(subscribe_events),
        )
        .route(
            "/v1/connections/{name}/event-subscriptions/{id}",
            delete(unsubscribe_events),
        )
        .route("/v1/connections/{name}/events", get(connection_events_page))
        // A webhook's address is its secret: no key comes with the post.
        .route(
            "/v1/hooks/{secret}",
            post(receive_hook).layer(axum::extract::DefaultBodyLimit::max(
                connection_events::MAX_HOOK_BODY,
            )),
        )
        .route(
            "/v1/connections/{name}/settings",
            put(set_connector_settings),
        )
        .route(
            "/v1/connections/{name}/secrets/{secret}",
            put(put_connector_secret).delete(remove_connector_secret),
        )
        .route(
            "/v1/connections/{name}/secrets/{secret}/check",
            post(check_connector_secret),
        )
        .route(
            "/v1/connectors/{name}/settings",
            put(set_connector_settings),
        )
        .route(
            "/v1/connectors/{name}/secrets/{secret}",
            put(put_connector_secret).delete(remove_connector_secret),
        )
        .route(
            "/v1/connectors/{name}/secrets/{secret}/check",
            post(check_connector_secret),
        )
        .route(
            "/v1/tools/mcp",
            post(mcp::handle).layer(axum::extract::DefaultBodyLimit::max(mcp::MAX_REQUEST_BYTES)),
        )
        // The model relay for the pool's sandbox hosts (RFC 0062, section
        // 4b): each host's agent-workspace calls the model here.
        .route(
            "/v1/model/v1/messages",
            post(relay::messages).layer(axum::extract::DefaultBodyLimit::max(
                runtime::broker::RELAY_BYTES,
            )),
        )
        .route(
            "/v1/model/v1/messages/count_tokens",
            post(relay::count_tokens).layer(axum::extract::DefaultBodyLimit::max(
                runtime::broker::RELAY_BYTES,
            )),
        )
        .fallback(not_a_route)
        .layer(middleware::from_fn_with_state(api.clone(), request_id))
        .with_state(api)
}

/// Every path no route has: the console's pages, for a `GET` outside
/// `/v1` while the console is on (RFC 0060), and `not found` otherwise,
/// in the API's form.
async fn not_a_route(
    State(api): State<Api>,
    method: axum::http::Method,
    uri: axum::http::Uri,
) -> Response {
    let path = uri.path();
    let in_the_api = path == "/v1" || path.starts_with("/v1/");
    let reading = method == axum::http::Method::GET || method == axum::http::Method::HEAD;
    if api.console && reading && !in_the_api {
        return console::answer(path);
    }
    StatusCode::NOT_FOUND.into_response()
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

/// Who a request counts against ([`rate::Rate`]): what it signs in with, or,
/// without that, where it goes, so that one flooded route leaves the others.
/// Kept as a hash, so no key stays in memory.
fn caller_of(req: &Request) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    // A sandbox host's model calls sign in with `x-api-key` (RFC 0062).
    let headers = req.headers();
    match headers
        .get(axum::http::header::AUTHORIZATION)
        .or_else(|| headers.get("x-api-key"))
    {
        Some(token) => token.as_bytes().hash(&mut hasher),
        None => req.uri().path().hash(&mut hasher),
    }
    hasher.finish()
}

/// Gives every request an id, answers with it, and logs one JSON line per
/// request. A middleware is a function axum runs around every handler;
/// `next.run` is the handler.
async fn request_id(State(api): State<Api>, mut req: Request, next: Next) -> Response {
    let id = request_id_of(&req);
    let method = req.method().to_string();
    let path = match req.uri().path() {
        // The rest of a webhook's address is its secret.
        p if p.starts_with("/v1/hooks/") => "/v1/hooks/...".to_string(),
        p => p.to_string(),
    };
    req.extensions_mut().insert(RequestId(id.clone()));
    let started = Instant::now();
    let mut resp = if api.rate.allows(caller_of(&req)) {
        next.run(req).await
    } else {
        ApiError::new(
            StatusCode::TOO_MANY_REQUESTS,
            "too_many_requests",
            "too many requests; wait a few seconds",
        )
        .into_response()
    };
    // The MCP door answers in JSON-RPC's own way.
    if path != "/v1/tools/mcp" {
        resp = in_the_apis_form(resp).await;
    }
    let c = &api.counters;
    c.requests.fetch_add(1, Ordering::Relaxed);
    if resp.status().is_client_error() {
        c.refused.fetch_add(1, Ordering::Relaxed);
    } else if resp.status().is_server_error() {
        c.failed.fetch_add(1, Ordering::Relaxed);
    }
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

/// A refusal axum made before a handler ran, such as a body that is not
/// the JSON the route takes or a path no route has, answered as every other
/// refusal is: `{"error": {"code", "message"}}`.
async fn in_the_apis_form(resp: Response) -> Response {
    let json = resp
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .is_some_and(|v| v.as_bytes().starts_with(b"application/json"));
    let status = resp.status();
    if !status.is_client_error() || json {
        return resp;
    }
    let (code, status) = match status {
        StatusCode::NOT_FOUND => ("not_found", status),
        StatusCode::METHOD_NOT_ALLOWED | StatusCode::PAYLOAD_TOO_LARGE => ("invalid", status),
        StatusCode::UNAUTHORIZED => ("unauthenticated", status),
        // A body axum could not read as the route's JSON.
        _ => ("invalid", StatusCode::BAD_REQUEST),
    };
    let text = axum::body::to_bytes(resp.into_body(), 64 * 1024)
        .await
        .map(|b| String::from_utf8_lossy(&b).trim().to_string())
        .unwrap_or_default();
    let message = if text.is_empty() {
        status
            .canonical_reason()
            .unwrap_or("refused")
            .to_lowercase()
    } else {
        text
    };
    ApiError::new(status, code, message).into_response()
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
            Error::Exists(_) | Error::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            Error::NotFound(_) => (StatusCode::NOT_FOUND, "not_found"),
            Error::Forbidden(_) => (StatusCode::FORBIDDEN, "forbidden"),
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

/// Who a request comes from: an application's key, or a signed-in person.
/// A handler that takes a `Caller` runs only for a valid one; implementing
/// `FromRequestParts` is how axum lets a handler ask for something read
/// from the request before its body.
pub enum Caller {
    Key(Key),
    /// A person, with the session they came with: a passkey's or a
    /// device's (RFC 0010).
    Person(Person, people::Session),
}

impl Caller {
    /// Refuses unless the caller may use `scope`. A person may use the
    /// scopes their role holds (RFC 0061), and their device's session those
    /// of them a device needs (RFC 0010).
    fn needs(&self, scope: &str) -> Result<(), ApiError> {
        match self {
            Caller::Person(person, _) if !person.role.may(scope) => Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                format!(
                    "your role, {}, may not use {scope}: ask an admin",
                    person.role.as_str()
                ),
            )),
            Caller::Person(_, session) if session.device && !device_may(scope) => {
                Err(Error::Forbidden(format!(
                    "a device's session may not use {scope}; use a passkey's"
                ))
                .into())
            }
            Caller::Person(..) => Ok(()),
            Caller::Key(key) if key.allows(scope) => Ok(()),
            Caller::Key(_) => Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                format!("this key does not carry the scope {scope}"),
            )),
        }
    }

    /// Refuses a person whose role is below `least`, letting a key by: for
    /// what only a person may do, which no scope names (RFC 0061).
    fn role(&self, least: people::Role, what: &str) -> Result<(), ApiError> {
        let rank = |r: people::Role| match r {
            people::Role::Viewer => 0,
            people::Role::Operator => 1,
            people::Role::Admin => 2,
        };
        match self {
            Caller::Person(person, _) if rank(person.role) < rank(least) => Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                format!(
                    "your role, {}, may not {what}: it needs {}",
                    person.role.as_str(),
                    match least {
                        people::Role::Admin => "an admin",
                        _ => "an operator or an admin",
                    }
                ),
            )),
            _ => Ok(()),
        }
    }

    /// Whether the caller reads what customers may have written: runs'
    /// tasks and answers. A viewer does not (RFC 0061).
    fn reads_content(&self) -> bool {
        !matches!(self, Caller::Person(p, _) if p.role == people::Role::Viewer)
    }

    /// Refuses unless the caller may use one of `scopes`: a read that a
    /// key allowed to change the same things may also make.
    fn needs_one_of(&self, scopes: &[&str]) -> Result<(), ApiError> {
        match self {
            Caller::Key(key) if !scopes.iter().any(|s| key.allows(s)) => Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "forbidden",
                format!("this key carries none of the scopes {}", scopes.join(", ")),
            )),
            Caller::Person(person, _) if !scopes.iter().any(|s| person.role.may(s)) => {
                Err(ApiError::new(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    format!(
                        "your role, {}, may use none of {}: ask an admin",
                        person.role.as_str(),
                        scopes.join(", ")
                    ),
                ))
            }
            _ => Ok(()),
        }
    }

    /// The signed-in person, refusing a key: what a key alone may never
    /// do, such as giving the project a connector's key.
    fn person(&self, what: &str) -> Result<&Person, ApiError> {
        match self {
            Caller::Person(person, _) => Ok(person),
            Caller::Key(_) => Err(Error::Forbidden(format!(
                "only a signed-in person may {what}, never an API key"
            ))
            .into()),
        }
    }

    /// The signed-in person with a passkey's session, refusing a key and a
    /// device's session: what changes who may act or which keys are kept,
    /// which a lost device must not reach (RFC 0010).
    fn passkey_person(&self, what: &str) -> Result<(&Person, &people::Session), ApiError> {
        match self {
            Caller::Person(person, session) if !session.device => Ok((person, session)),
            Caller::Person(..) => Err(Error::Forbidden(format!(
                "a device's session may not {what}; use a passkey's"
            ))
            .into()),
            Caller::Key(_) => Err(Error::Forbidden(format!(
                "only a signed-in person may {what}, never an API key"
            ))
            .into()),
        }
    }

    /// Refuses a session not signed in for just now, letting a key by: for
    /// what gives someone a way in or takes one away. The application signs
    /// the person in again and repeats the request with the new session.
    fn fresh(&self, what: &str) -> Result<(), ApiError> {
        match self {
            Caller::Person(_, session) if !session.fresh => Err(ApiError::new(
                StatusCode::FORBIDDEN,
                "sign_in_again",
                format!(
                    "sign in again to {what}: it needs a sign-in from the last {} minutes",
                    people::FRESH_MINUTES
                ),
            )),
            _ => Ok(()),
        }
    }

    /// Refuses a device's session, letting a key or a passkey's session by.
    fn not_device(&self, what: &str) -> Result<(), ApiError> {
        match self {
            Caller::Person(_, session) if session.device => Err(Error::Forbidden(format!(
                "a device's session may not {what}; use a passkey's"
            ))
            .into()),
            _ => Ok(()),
        }
    }

    fn project_id(&self) -> &str {
        match self {
            Caller::Key(key) => &key.project_id,
            Caller::Person(person, _) => &person.project_id,
        }
    }

    /// Who did a change, in the audit chain.
    fn actor(&self) -> Actor {
        match self {
            Caller::Key(key) => Actor {
                kind: "key".into(),
                id: key.id.clone(),
            },
            Caller::Person(person, _) => person.actor(),
        }
    }
}

/// Whether a device's session may use `scope`: reading, and working with
/// the agents as they are set up. A lost device changes nothing else.
fn device_may(scope: &str) -> bool {
    scope.ends_with(":read")
        || matches!(
            scope,
            "runs:start"
                | "runs:stop"
                | "files:write"
                | "briefs:write"
                | "escalations:write"
                | "signals:send"
        )
}

/// The token after `Bearer `, if the request sent one.
fn bearer(parts: &Parts) -> Option<&str> {
    parts
        .headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
}

impl FromRequestParts<Api> for Caller {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, api: &Api) -> Result<Caller, ApiError> {
        let unauthenticated =
            |why: &str| ApiError::new(StatusCode::UNAUTHORIZED, "unauthenticated", why.to_string());
        let token = bearer(parts).ok_or_else(|| {
            unauthenticated("send an API key or a session as Authorization: Bearer ...")
        })?;
        let conn = api.pool.get().await.map_err(Error::from)?;
        if token.starts_with(people::SESSION_START) {
            return match people::session(&**conn, token).await? {
                Some((person, session)) => Ok(Caller::Person(person, session)),
                None => Err(unauthenticated(
                    "this session ended or expired; sign in again",
                )),
            };
        }
        match keys::verify(&**conn, token).await? {
            Some(key) if key.expired(chrono::Utc::now()) => Err(ApiError::new(
                StatusCode::UNAUTHORIZED,
                "key_expired",
                format!(
                    "this key, {}, expired: an admin makes or rotates one on the API keys page",
                    key.name
                ),
            )),
            Some(key) => {
                // When it was last used, for the API keys page (RFC 0061).
                // Its write failing refuses nothing: the key is good.
                let _ = keys::used(&**conn, &key).await;
                Ok(Caller::Key(key))
            }
            None => Err(unauthenticated("this key is not valid, or was revoked")),
        }
    }
}

/// The counters, in Prometheus' text format. They are counts only, so they
/// need no key; the server answers on its own machine unless told
/// otherwise.
async fn metrics(State(api): State<Api>) -> Response {
    let c = &api.counters;
    let mut text = String::new();
    for (name, help, value) in [
        (
            "fella_requests_total",
            "Requests answered since the server started.",
            &c.requests,
        ),
        (
            "fella_refused_total",
            "Requests answered with a 4xx status.",
            &c.refused,
        ),
        (
            "fella_failed_total",
            "Requests answered with a 5xx status.",
            &c.failed,
        ),
        (
            "fella_replayed_total",
            "Requests answered from an idempotency key.",
            &c.replayed,
        ),
        (
            "fella_runs_requested_total",
            "Runs asked for.",
            &c.runs_requested,
        ),
        (
            "fella_runs_blocked_total",
            "Runs pre-flight kept from starting.",
            &c.runs_blocked,
        ),
    ] {
        text.push_str(&format!(
            "# HELP {name} {help}\n# TYPE {name} counter\n{name} {}\n",
            value.load(Ordering::Relaxed)
        ));
    }
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4",
        )],
        text,
    )
        .into_response()
}

/// A creating request's idempotency key, if it sent one, and what the
/// request is. A handler checks it first in its transaction, and keeps its
/// answer in the same transaction.
struct Once {
    key: Option<String>,
    request: Vec<u8>,
}

impl Once {
    fn new(headers: &HeaderMap, method: &str, uri: &Uri, body: &impl Serialize) -> Once {
        let key = headers
            .get("idempotency-key")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.trim().to_string());
        let body = serde_json::to_value(body).unwrap_or(Value::Null);
        Once {
            key,
            request: idempotency::fingerprint(method, uri.path(), &body),
        }
    }

    /// The first answer, when this request is a retry.
    async fn replay(
        &self,
        api: &Api,
        tx: &tokio_postgres::Transaction<'_>,
        project_id: &str,
    ) -> Result<Option<Response>, ApiError> {
        let Some(key) = &self.key else {
            return Ok(None);
        };
        match idempotency::begin(tx, project_id, key, &self.request).await? {
            Some(kept) => {
                api.counters.replayed.fetch_add(1, Ordering::Relaxed);
                let status = StatusCode::from_u16(kept.status).unwrap_or(StatusCode::OK);
                Ok(Some((status, Json(kept.body)).into_response()))
            }
            None => Ok(None),
        }
    }

    /// Keeps the answer with the key, and gives it.
    async fn keep(
        &self,
        tx: &tokio_postgres::Transaction<'_>,
        project_id: &str,
        status: StatusCode,
        body: &impl Serialize,
    ) -> Result<Response, ApiError> {
        let body = serde_json::to_value(body).map_err(|e| Error::Invalid(e.to_string()))?;
        if let Some(key) = &self.key {
            let kept = Kept {
                status: status.as_u16(),
                body: body.clone(),
            };
            idempotency::finish(tx, project_id, key, &self.request, &kept).await?;
        }
        Ok((status, Json(body)).into_response())
    }
}

async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

/// One part of the server, as `/v1/health/parts` shows it.
fn part(name: &str, status: &str, detail: impl Into<String>) -> Value {
    json!({ "name": name, "status": status, "detail": detail.into() })
}

/// A worker that notes when it finishes a turn: running if it did within
/// `fresh` seconds, down if it did before but not lately, not set up if
/// it never has.
fn worker_part(name: &str, beat: &AtomicI64, fresh: i64, what: &str) -> Value {
    let at = beat.load(Ordering::Relaxed);
    if at == 0 {
        return part(name, "not set up", format!("{what}: it has not run"));
    }
    let ago = (chrono::Utc::now().timestamp() - at).max(0);
    if ago <= fresh {
        part(name, "ok", format!("{what}: last ran {ago}s ago"))
    } else {
        part(name, "down", format!("{what}: last ran {ago}s ago"))
    }
}

/// The server's parts, each well or not: the database, the broker, and
/// the workers that run inside the server (RFC 0008). `/v1/health` stays
/// the cheap answer for a probe.
async fn health_parts(State(api): State<Api>, _caller: Caller) -> Answer {
    let database = match api.pool.get().await {
        Ok(conn) => match conn.query_one("SELECT 1", &[]).await {
            Ok(_) => part("database", "ok", "answering"),
            Err(e) => part("database", "down", e.to_string()),
        },
        Err(e) => part("database", "down", e.to_string()),
    };
    let broker = match api.broker.status().await {
        Ok(s) if s.status == "ok" => part("broker", "ok", s.describe),
        Ok(s) => part("broker", "down", s.detail),
        Err(why) => part("broker", "down", why),
    };
    let shifts = match api.wakes {
        Some(_) => part(
            "agent-shift",
            "ok",
            "the worker that turns wakes into shifts",
        ),
        None => part("agent-shift", "not set up", "wakes are not running"),
    };
    let herald = match &api.notices_sent {
        Some(sent) if sent.has_changed().is_ok() => {
            part("agent-herald", "ok", "the worker that routes notices")
        }
        Some(_) => part("agent-herald", "down", "the notices worker has stopped"),
        None => part("agent-herald", "not set up", "notices are not running"),
    };
    // Each sandbox host the profiles name (RFC 0062), as the worker last
    // heard from it.
    let hosts = match api.pool.get().await {
        Ok(conn) => runtime::sandbox_hosts::list(&**conn)
            .await
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let c = &api.counters;
    let mut parts = vec![
        database,
        broker,
        shifts,
        herald,
        worker_part(
            "run-worker",
            &c.run_worker_beat,
            30,
            "starts and follows runs",
        ),
        worker_part(
            "event-webhook",
            &c.events_beat,
            30,
            "sends the audit chain to the application",
        ),
        // Every 30 cycles of the worker, so about every 30 seconds.
        worker_part(
            "escalation-check",
            &c.escalations_beat,
            300,
            "steps stuck work through its policy",
        ),
    ];
    // The pool of hosts on demand, when the server has one.
    if let Some(host_pool) = runtime::host_pool::get()
        && let Ok(conn) = api.pool.get().await
        && let Ok((starting, ready, spent)) = runtime::host_pool::summary(&**conn).await
    {
        let problem = host_pool.last_problem();
        let c = &host_pool.config;
        parts.push(part(
            "sandbox host pool",
            if problem.is_empty() { "ok" } else { "down" },
            format!(
                "{ready} ready and {starting} starting, of {} to {} {} hosts in {}; {spent:.2} spent on them{}",
                c.min,
                c.max,
                c.server_type,
                c.location,
                if problem.is_empty() { String::new() } else { format!("; {problem}") }
            ),
        ));
    }
    for h in hosts {
        let runs = match h.runs {
            1 => "1 run going".to_string(),
            n => format!("{n} runs going"),
        };
        parts.push(part(
            &format!("sandbox host {}", h.url),
            if h.ok { "ok" } else { "down" },
            format!("{}; {runs}", h.detail),
        ));
    }
    Ok(Json(json!({ "parts": parts })).into_response())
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
    let project = keys::project(&**conn, caller.project_id()).await?;
    Ok(Json(project).into_response())
}

async fn list_keys(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("keys:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let keys = keys::keys(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "keys": keys })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewKeyRequest {
    name: String,
    scopes: Vec<String>,
    /// When it stops working; left out, it never does.
    #[serde(default)]
    expires_at: Option<chrono::DateTime<chrono::Utc>>,
}

async fn create_key(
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
async fn rotate_key(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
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

async fn revoke_key(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("keys:write")?;
    caller.not_device("revoke API keys")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let key = keys::revoke(&tx, &caller.actor(), caller.project_id(), &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(key).into_response())
}

#[derive(Deserialize)]
struct AuditQuery {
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

async fn list_audit(State(api): State<Api>, caller: Caller, Query(q): Query<AuditQuery>) -> Answer {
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
struct AreasQuery {
    /// Only events from the last this many days.
    days: Option<i64>,
    /// Only events at or after this time (RFC 3339), in place of `days`.
    from: Option<chrono::DateTime<chrono::Utc>>,
    /// Only events before this time (RFC 3339).
    to: Option<chrono::DateTime<chrono::Utc>>,
}

/// The areas of the project's actions with how many events each has, and
/// how many of those are routine.
async fn audit_areas(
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
struct RecordEvents {
    events: Vec<runtime::app_events::NewEvent>,
}

/// Records an application's own events in the project's chain, in order
/// and in one transaction. The chain shows the calling key as the actor;
/// the actor the application names is in each event's data as `by`
/// (RFC 0008).
async fn record_events(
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

async fn verify_audit(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("audit:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let v = audit::verify(&**conn, caller.project_id()).await?;
    Ok(Json(v).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InviteRequest {
    name: String,
    /// What they may do. Left out, a person invited by a key, the
    /// project's first, is an admin, and one invited by a person an
    /// operator.
    #[serde(default)]
    role: Option<people::Role>,
}

/// Adds a person and gives the code that lets them register a passkey,
/// shown once. Recorded as `person.invited`.
async fn invite_person(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<InviteRequest>,
) -> Answer {
    caller.needs("people:write")?;
    caller.not_device("invite people")?;
    caller.fresh("invite people")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let role = req.role.unwrap_or(match caller {
        Caller::Key(_) => people::Role::Admin,
        Caller::Person(..) => people::Role::Operator,
    });
    let invited =
        people::invite(&tx, &caller.actor(), caller.project_id(), &req.name, role).await?;
    tx.commit().await.map_err(Error::from)?;
    let body = json!({
        "person": invited.person,
        "invite": invited.code,
        "expires_at": runtime::gojson::time(&invited.expires_at),
    });
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

/// Removes a person who has left, by an admin with a passkey's session.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SignInLinkRequest {
    /// Whether the person's passkeys, recovery codes and sessions stop
    /// working: for a lost device. Kept, for an address that moved.
    remove_old: bool,
}

/// A new sign-in link for someone already in the project, who stays the
/// same person (RFC 0061). An admin's, signed in with a passkey: a key
/// could otherwise make itself a way in as any person.
async fn make_sign_in_link(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<SignInLinkRequest>,
) -> Answer {
    caller.passkey_person("make a sign-in link")?;
    caller.needs("people:write")?;
    caller.role(people::Role::Admin, "make a sign-in link")?;
    caller.fresh("make a sign-in link")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let made = people::sign_in_link(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &id,
        req.remove_old,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    let body = json!({
        "person": made.person,
        "invite": made.code,
        "link": format!("{}/join#{}", api.origin, made.code),
        "expires_at": runtime::gojson::time(&made.expires_at),
    });
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

async fn remove_person(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    let (by, _) = caller.passkey_person("remove a person")?;
    caller.role(people::Role::Admin, "remove a person")?;
    caller.fresh("remove a person")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let removed = people::remove(&tx, by, &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(removed).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoleRequest {
    role: people::Role,
}

/// Gives a person another role (RFC 0061): an admin's, with a passkey's
/// session signed in for just now. Recorded as `person.role_changed`.
async fn set_person_role(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<RoleRequest>,
) -> Answer {
    caller.passkey_person("change a person's role")?;
    caller.needs("people:write")?;
    caller.fresh("change a person's role")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let person = people::set_role(&tx, &caller.actor(), caller.project_id(), &id, req.role).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(person).into_response())
}

/// The signed-in person, their role and the scopes it holds (RFC 0061):
/// what a page shows them, while the server refuses the rest either way.
async fn get_me(caller: Caller) -> Answer {
    let person = caller.person("ask who they are")?;
    Ok(Json(json!({
        "person": person,
        "role": person.role,
        "scopes": person.role.scopes(),
    }))
    .into_response())
}

async fn list_people(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("people:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let people = people::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "people": people })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartRegistration {
    invite: String,
}

/// The invite is the proof: no key or session is needed.
async fn start_registration(State(api): State<Api>, Json(req): Json<StartRegistration>) -> Answer {
    let conn = api.pool.get().await.map_err(Error::from)?;
    let person = people::invited(&**conn, &req.invite)
        .await?
        .ok_or_else(|| {
            Error::Invalid("this invite is not valid, was used, or has expired".into())
        })?;
    let (ceremony, options) = api.passkeys.start_registration(&person, &req.invite)?;
    Ok(Json(json!({ "ceremony": ceremony, "options": options })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FinishRegistration {
    ceremony: String,
    credential: webauthn_rs::prelude::RegisterPublicKeyCredential,
    #[serde(default)]
    name: String,
}

/// Keeps the passkey, uses the invite up and signs the person in.
async fn finish_registration(
    State(api): State<Api>,
    Json(req): Json<FinishRegistration>,
) -> Answer {
    let registered = api
        .passkeys
        .finish_registration(&req.ceremony, &req.credential)?;
    let Registering::Invite(invite) = &registered.by else {
        return Err(Error::Invalid("this ceremony adds a passkey: finish it there".into()).into());
    };
    let stored = serde_json::to_value(&registered.passkey)
        .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let (person, passkey_id) = people::add_passkey(&tx, invite, &req.name, &stored).await?;
    let session = people::sign_in(&tx, &person, &passkey_id, &stored).await?;
    // With the first passkey, the codes to sign in without one, shown once.
    let first = people::passkeys(&*tx, &person.id).await?.len() == 1;
    let recovery_codes = if first {
        people::make_recovery_codes(&tx, &person).await?
    } else {
        Vec::new()
    };
    tx.commit().await.map_err(Error::from)?;
    let body = json!({ "person": person, "session": session, "recovery_codes": recovery_codes });
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

/// The signed-in person's passkeys, without their keys.
async fn list_passkeys(State(api): State<Api>, caller: Caller) -> Answer {
    let person = caller.person("list their passkeys")?.clone();
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = people::passkey_list(&**conn, &person.id).await?;
    let left = people::recovery_codes_left(&**conn, &person.id).await?;
    Ok(Json(json!({ "passkeys": list, "recovery_codes_left": left })).into_response())
}

/// Removes one of the caller's own passkeys, and ends the sessions it
/// opened; the last one is refused (RFC 0061).
async fn remove_passkey(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    let person = caller
        .passkey_person("remove a passkey")
        .map(|(p, _)| p)?
        .clone();
    caller.fresh("remove a passkey")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    people::remove_passkey(&tx, &person, &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// A signed-in person starts adding another passkey.
async fn start_adding_passkey(State(api): State<Api>, caller: Caller) -> Answer {
    let person = caller
        .passkey_person("add a passkey")
        .map(|(p, _)| p)?
        .clone();
    caller.fresh("add a passkey")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let existing: Vec<webauthn_rs::prelude::Passkey> = people::passkeys(&**conn, &person.id)
        .await?
        .into_iter()
        .filter_map(|p| serde_json::from_value(p.credential).ok())
        .collect();
    let (ceremony, options) = api.passkeys.start_adding(&person, &existing)?;
    Ok(Json(json!({ "ceremony": ceremony, "options": options })).into_response())
}

/// Keeps the passkey a signed-in person added.
async fn finish_adding_passkey(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<FinishRegistration>,
) -> Answer {
    let person = caller
        .passkey_person("add a passkey")
        .map(|(p, _)| p)?
        .clone();
    let registered = api
        .passkeys
        .finish_registration(&req.ceremony, &req.credential)?;
    if registered.by != Registering::Person(person.id.clone()) {
        return Err(Error::Invalid("this ceremony was started for someone else".into()).into());
    }
    let stored = serde_json::to_value(&registered.passkey)
        .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let passkey_id = people::add_another_passkey(&tx, &person, &req.name, &stored).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "passkey_id": passkey_id })),
    )
        .into_response())
}

/// A signed-in person's new recovery codes, shown once; the unused ones
/// they had stop working.
async fn new_recovery_codes(State(api): State<Api>, caller: Caller) -> Answer {
    let person = caller
        .passkey_person("make recovery codes")
        .map(|(p, _)| p)?
        .clone();
    caller.fresh("make recovery codes")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let codes = people::make_recovery_codes(&tx, &person).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "recovery_codes": codes })),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Recover {
    code: String,
}

/// Signs a person in with a recovery code, which is then used up.
async fn recover(State(api): State<Api>, Json(req): Json<Recover>) -> Answer {
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let r = people::recover(&tx, &req.code).await?;
    tx.commit().await.map_err(Error::from)?;
    let body = json!({ "person": r.person, "session": r.session, "left": r.left });
    Ok(Json(body).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartSignIn {
    /// Empty: the browser offers the passkeys it holds for this site, and
    /// the answer says whose it is (RFC 0060).
    #[serde(default)]
    person_id: Option<String>,
}

/// A person's passkeys, each by its id, as webauthn-rs reads them.
async fn passkeys_of<C: tokio_postgres::GenericClient>(
    c: &C,
    person_id: &str,
) -> Result<Vec<(String, webauthn_rs::prelude::Passkey)>, Error> {
    let mut passkeys = Vec::new();
    for stored in people::passkeys(c, person_id).await? {
        let passkey = serde_json::from_value(stored.credential)
            .map_err(|e| Error::Invalid(format!("a stored passkey: {e}")))?;
        passkeys.push((stored.id, passkey));
    }
    Ok(passkeys)
}

async fn start_sign_in(State(api): State<Api>, Json(req): Json<StartSignIn>) -> Answer {
    let Some(person_id) = req.person_id else {
        let (ceremony, options) = api.passkeys.start_discovery()?;
        return Ok(Json(json!({ "ceremony": ceremony, "options": options })).into_response());
    };
    let conn = api.pool.get().await.map_err(Error::from)?;
    let person = people::get(&**conn, &person_id).await?;
    let passkeys = passkeys_of(&**conn, &person.id).await?;
    let (ceremony, options) = api
        .passkeys
        .start_sign_in(person, passkeys, Purpose::SignIn)?;
    Ok(Json(json!({ "ceremony": ceremony, "options": options })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FinishSignIn {
    ceremony: String,
    credential: webauthn_rs::prelude::PublicKeyCredential,
}

async fn finish_sign_in(State(api): State<Api>, Json(req): Json<FinishSignIn>) -> Answer {
    let signed_in = if api.passkeys.is_discovery(&req.ceremony) {
        // The passkey says whose it is; its signature is then checked
        // against that person's passkeys alone. A person who does not
        // exist is refused as an unknown passkey, not as a missing person.
        let person_id = api.passkeys.discovered(&req.credential)?;
        let conn = api.pool.get().await.map_err(Error::from)?;
        let person = people::get(&**conn, &person_id)
            .await
            .map_err(|_| Error::Invalid("an unknown passkey".into()))?;
        let passkeys = passkeys_of(&**conn, &person.id).await?;
        drop(conn);
        api.passkeys
            .finish_discovery(&req.ceremony, &req.credential, person, passkeys)?
    } else {
        api.passkeys
            .finish_sign_in(&req.ceremony, &req.credential, &Purpose::SignIn)?
    };
    let stored = serde_json::to_value(&signed_in.passkey)
        .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let session = people::sign_in(&tx, &signed_in.person, &signed_in.passkey_id, &stored).await?;
    tx.commit().await.map_err(Error::from)?;
    let body = json!({ "person": signed_in.person, "session": session });
    Ok(Json(body).into_response())
}

/// Ends the session the request presents. A key has no session to end.
async fn sign_out(State(api): State<Api>, parts: axum::http::HeaderMap) -> Answer {
    let token = parts
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| t.starts_with(people::SESSION_START))
        .ok_or_else(|| {
            ApiError::new(
                StatusCode::UNAUTHORIZED,
                "unauthenticated",
                "send the session to end as Authorization: Bearer fs_...",
            )
        })?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    people::sign_out(&tx, token).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct IssueSession {
    name: String,
}

/// Issues a session to one of the signed-in person's devices (RFC 0010),
/// by a passkey's session only. Its token is in this answer only.
async fn issue_session(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<IssueSession>,
) -> Answer {
    let (person, session) = caller.passkey_person("issue a session")?;
    caller.fresh("issue a session")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let issued = people::issue_device(&tx, person, session, &req.name).await?;
    tx.commit().await.map_err(Error::from)?;
    let mut body =
        serde_json::to_value(&issued.session).map_err(|e| Error::Invalid(e.to_string()))?;
    body["token"] = json!(issued.token);
    Ok((StatusCode::CREATED, Json(body)).into_response())
}

/// The signed-in person's open sessions, passkeys' and devices'.
async fn list_sessions(State(api): State<Api>, caller: Caller) -> Answer {
    let Caller::Person(person, session) = &caller else {
        return Err(Error::Forbidden(
            "only a signed-in person may list their sessions, never an API key".into(),
        )
        .into());
    };
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = people::sessions(&**conn, &person.id, &session.id).await?;
    Ok(Json(json!({ "sessions": list })).into_response())
}

/// Ends one of the signed-in person's own sessions.
async fn end_session(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    let person = caller.person("end a session")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    people::end_session(&tx, person, &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// The organisation: grades, roles, groups and members (RFC 0001, step 2).
// Each change runs in one transaction with the rules over the whole tree;
// a change that breaks one is refused with every problem it causes.

async fn list_grades(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("org:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let grades = org::grades(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "grades": grades })).into_response())
}

async fn create_grade(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Json(input): Json<GradeInput>,
) -> Answer {
    caller.needs("org:write")?;
    let once = Once::new(&headers, "POST", &uri, &input);
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let grade = org::put_grade(&tx, &caller.actor(), caller.project_id(), None, input).await?;
    let answer = once
        .keep(&tx, caller.project_id(), StatusCode::CREATED, &grade)
        .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(answer)
}

async fn replace_grade(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(input): Json<GradeInput>,
) -> Answer {
    caller.needs("org:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let grade = org::put_grade(&tx, &caller.actor(), caller.project_id(), Some(&id), input).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(grade).into_response())
}

async fn list_roles(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("org:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let roles = org::roles(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "roles": roles })).into_response())
}

async fn create_role(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Json(input): Json<RoleInput>,
) -> Answer {
    caller.needs("org:write")?;
    let once = Once::new(&headers, "POST", &uri, &input);
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let role = org::put_role(&tx, &caller.actor(), caller.project_id(), None, input).await?;
    let answer = once
        .keep(&tx, caller.project_id(), StatusCode::CREATED, &role)
        .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(answer)
}

async fn replace_role(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(input): Json<RoleInput>,
) -> Answer {
    caller.needs("org:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let role = org::put_role(&tx, &caller.actor(), caller.project_id(), Some(&id), input).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(role).into_response())
}

async fn list_groups(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("org:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let groups = org::groups(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "groups": groups })).into_response())
}

/// A group to create: its place, and the id the application chose, a
/// UUID, or none for a new one.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct NewGroup {
    #[serde(default)]
    id: Option<String>,
    name: String,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    lead_id: Option<String>,
}

async fn create_group(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Json(req): Json<NewGroup>,
) -> Answer {
    caller.needs("org:write")?;
    let once = Once::new(&headers, "POST", &uri, &req);
    let input = GroupInput {
        name: req.name,
        parent_id: req.parent_id,
        lead_id: req.lead_id,
    };
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let group = org::create_group(
        &tx,
        &caller.actor(),
        caller.project_id(),
        req.id.as_deref(),
        input,
    )
    .await?;
    let answer = once
        .keep(&tx, caller.project_id(), StatusCode::CREATED, &group)
        .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(answer)
}

async fn replace_group(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(input): Json<GroupInput>,
) -> Answer {
    caller.needs("org:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let group = org::put_group(&tx, &caller.actor(), caller.project_id(), Some(&id), input).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(group).into_response())
}

async fn list_members(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("org:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let members = org::members(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "members": members })).into_response())
}

/// A new member: a person of the project, or an agent, and their place.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct NewMember {
    /// The id the application chose, a UUID, or none for a new one.
    #[serde(default)]
    id: Option<String>,
    kind: String,
    #[serde(default)]
    person_id: Option<String>,
    #[serde(default)]
    name: String,
    #[serde(default)]
    group_id: Option<String>,
    #[serde(default)]
    role_id: Option<String>,
    #[serde(default)]
    grade_id: Option<String>,
    #[serde(default)]
    manager_id: Option<String>,
}

async fn add_member(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Json(req): Json<NewMember>,
) -> Answer {
    caller.needs("org:write")?;
    let once = Once::new(&headers, "POST", &uri, &req);
    let place = Place {
        name: req.name,
        group_id: req.group_id,
        role_id: req.role_id,
        grade_id: req.grade_id,
        manager_id: req.manager_id,
    };
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let member = org::add_member_with_id(
        &tx,
        &caller.actor(),
        caller.project_id(),
        req.id.as_deref(),
        &req.kind,
        req.person_id.as_deref(),
        place,
    )
    .await?;
    let answer = once
        .keep(&tx, caller.project_id(), StatusCode::CREATED, &member)
        .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(answer)
}

async fn move_member(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(place): Json<Place>,
) -> Answer {
    caller.needs("org:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let member = org::move_member(&tx, &caller.actor(), caller.project_id(), &id, place).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(member).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewStatus {
    /// `active`, `paused` or `retired`.
    status: String,
    #[serde(default)]
    reason: String,
}

/// Pauses, resumes or retires a member. Retiring stops its runs not yet
/// ended, in the same transaction.
async fn set_member_status(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<NewStatus>,
) -> Answer {
    caller.needs("org:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let member = org::set_status(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &id,
        &req.status,
        &req.reason,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(member).into_response())
}

// Agents' settings and what they are checked against: the tool catalog,
// provider profiles and tiers (RFC 0001, step 2).

async fn list_tools(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("agents:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let tools = agents::tools(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "tools": tools })).into_response())
}

async fn add_tool(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Json(tool): Json<Tool>,
) -> Answer {
    caller.needs("agents:write")?;
    let once = Once::new(&headers, "POST", &uri, &tool);
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    destructive_by_a_person(&*tx, &caller, &tool).await?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let tool = agents::add_tool(&tx, &caller.actor(), caller.project_id(), tool).await?;
    let answer = once
        .keep(&tx, caller.project_id(), StatusCode::CREATED, &tool)
        .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(answer)
}

/// A connector action that deletes or cannot be undone joins the catalog
/// only by a person (RFC 0013): no key, however scoped, turns one on.
async fn destructive_by_a_person<C: tokio_postgres::GenericClient>(
    c: &C,
    caller: &Caller,
    tool: &Tool,
) -> Result<(), ApiError> {
    if tool.kind != "connector" {
        return Ok(());
    }
    let found = runtime::connectors::described(c, caller.project_id(), &tool.name).await?;
    if found.is_some_and(|f| f.level == runtime::connectors::Level::Destructive) {
        caller.person(&format!(
            "turn on {}, which deletes or cannot be undone",
            tool.name
        ))?;
    }
    Ok(())
}

async fn list_profiles(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("agents:read")?;
    let list = profiles::Store::new(api.pool.clone())
        .list(caller.project_id())
        .await?;
    Ok(Json(json!({ "profiles": list })).into_response())
}

async fn create_profile(
    State(api): State<Api>,
    caller: Caller,
    Json(profile): Json<Profile>,
) -> Answer {
    caller.needs("agents:write")?;
    let made = profiles::Store::new(api.pool.clone())
        .create(&caller.actor(), caller.project_id(), profile)
        .await?;
    Ok((StatusCode::CREATED, Json(made)).into_response())
}

async fn change_profile(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(profile): Json<Profile>,
) -> Answer {
    caller.needs("agents:write")?;
    let changed = profiles::Store::new(api.pool.clone())
        .change(&caller.actor(), caller.project_id(), &id, profile)
        .await?;
    Ok(Json(changed).into_response())
}

async fn list_tiers(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("agents:read")?;
    let list = tiers::Store::new(api.pool.clone())
        .list(caller.project_id())
        .await?;
    Ok(Json(json!({ "tiers": list })).into_response())
}

/// Sets what a tier runs on; a body of `null` clears it.
async fn set_tier(
    State(api): State<Api>,
    caller: Caller,
    Path(tier): Path<i16>,
    Json(to): Json<Option<Tier>>,
) -> Answer {
    caller.needs("agents:write")?;
    let set = tiers::Store::new(api.pool.clone())
        .set(&caller.actor(), caller.project_id(), tier, to)
        .await?;
    Ok(Json(json!({ "tier": tier, "to": set })).into_response())
}

/// The most a request saving a skill may be (RFC 0052): 5 MB of files,
/// with room for base64.
const SKILL_REQUEST_BYTES: usize = 8 << 20;

/// One file of a skill being saved: its words, or its bytes in base64.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillFileIn {
    path: String,
    text: Option<String>,
    base64: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SkillIn {
    files: Vec<SkillFileIn>,
    source: Option<String>,
    expect_version: Option<i32>,
}

#[derive(Deserialize)]
struct SkillQuery {
    version: Option<i32>,
}

async fn list_skills(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("agents:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let skills = runtime::skill_library::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "skills": skills })).into_response())
}

async fn get_skill(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Query(q): Query<SkillQuery>,
) -> Answer {
    caller.needs("agents:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let v = runtime::skill_library::get(&**conn, caller.project_id(), &name, q.version).await?;
    Ok(Json(v).into_response())
}

#[derive(Deserialize)]
struct SkillFileQuery {
    path: String,
    version: Option<i32>,
}

/// One file of a library skill as text (RFC 0054).
async fn skill_file(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Query(q): Query<SkillFileQuery>,
) -> Answer {
    caller.needs("agents:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let f =
        runtime::skill_library::file_text(&**conn, caller.project_id(), &name, &q.path, q.version)
            .await?;
    Ok(Json(f).into_response())
}

/// Saves a skill's files as a new version (RFC 0052), or answers the
/// current one, unchanged, when they are the same.
async fn save_skill(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(body): Json<SkillIn>,
) -> Answer {
    use base64::Engine as _;
    caller.needs("agents:write")?;
    refuse_plugin_owned(&api, caller.project_id(), &name).await?;
    let mut files = Vec::new();
    for f in body.files {
        let bytes = match (f.text, f.base64) {
            (Some(t), None) => t.into_bytes(),
            (None, Some(b)) => base64::engine::general_purpose::STANDARD
                .decode(b.as_bytes())
                .map_err(|e| Error::Invalid(format!("{} is not base64: {e}", f.path)))?,
            _ => {
                return Err(
                    Error::Invalid(format!("{} gives one of text and base64", f.path)).into(),
                );
            }
        };
        files.push(runtime::skill_library::NewFile {
            path: f.path,
            bytes,
        });
    }
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let saved = runtime::skill_library::save(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &name,
        runtime::skill_library::Save {
            files,
            source: body.source,
            expect_version: body.expect_version,
        },
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    let status = if saved.unchanged {
        StatusCode::OK
    } else {
        StatusCode::CREATED
    };
    Ok((status, Json(saved)).into_response())
}

async fn remove_skill(State(api): State<Api>, caller: Caller, Path(name): Path<String>) -> Answer {
    caller.needs("agents:write")?;
    refuse_plugin_owned(&api, caller.project_id(), &name).await?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::skill_library::remove(&tx, &caller.actor(), caller.project_id(), &name).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Refuses changing a skill an installed plugin brought (RFC 0053): its
/// next update would overwrite the change without anyone being told.
async fn refuse_plugin_owned(api: &Api, project_id: &str, name: &str) -> Result<(), ApiError> {
    let conn = api.pool.get().await.map_err(Error::from)?;
    match runtime::plugins::owner_of(&**conn, project_id, name).await? {
        Some(plugin) => Err(ApiError::new(
            StatusCode::CONFLICT,
            "plugin_owned",
            format!("the skill {name} is the plugin {plugin}'s: update or remove the plugin"),
        )),
        None => Ok(()),
    }
}

async fn list_plugins(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("plugins:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let plugins = runtime::plugins::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "plugins": plugins })).into_response())
}

async fn get_plugin(State(api): State<Api>, caller: Caller, Path(name): Path<String>) -> Answer {
    caller.needs("plugins:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let plugin = runtime::plugins::get(&**conn, caller.project_id(), &name).await?;
    Ok(Json(plugin).into_response())
}

/// Scans an installed plugin's files again (RFC 0056): advice for a
/// person deciding whether to trust it, never a decision.
async fn scan_plugin(State(api): State<Api>, caller: Caller, Path(name): Path<String>) -> Answer {
    caller.needs("plugins:read")?;
    let scan = runtime::plugins::scan_installed(
        &api.pool,
        &api.plugins,
        &api.http,
        caller.project_id(),
        &name,
    )
    .await?;
    Ok(Json(scan).into_response())
}

/// Plans installing, updating or removing a plugin (RFC 0053): read from
/// its source, kept an hour, nothing written. An update to the release
/// installed already makes no plan: 200 with `unchanged`.
async fn plan_plugin(
    State(api): State<Api>,
    caller: Caller,
    Json(body): Json<runtime::plugins::PlanRequest>,
) -> Answer {
    caller.needs("plugins:write")?;
    use runtime::plugins::Planned;
    let planned = runtime::plugins::plan(
        &api.pool,
        &api.plugins,
        &api.http,
        &caller.actor(),
        caller.project_id(),
        body,
    )
    .await?;
    Ok(match planned {
        Planned::Plan(plan) => (StatusCode::CREATED, Json(plan)).into_response(),
        Planned::Unchanged(plugin) => {
            Json(json!({ "unchanged": true, "plugin": plugin })).into_response()
        }
        Planned::GitMissing => git_missing().into_response(),
    })
}

/// A plugin from a git repository, on a machine without `git`.
fn git_missing() -> ApiError {
    ApiError::new(
        StatusCode::CONFLICT,
        "git_missing",
        "a plugin from a git repository needs git on the server's machine",
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplyIn {
    fingerprint: String,
}

/// Applies a plan when it is still the change shown: 409 `changed` with
/// the new plan when it is not, 410 when it was applied, replaced or
/// expired.
async fn apply_plugin(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(body): Json<ApplyIn>,
) -> Answer {
    use runtime::plugins::Applied;
    caller.needs("plugins:write")?;
    // Applying changes what every agent given those skills reads, so a
    // person's session needs a recent sign-in, as inviting someone does
    // (RFC 0064); a key applies as before.
    caller.fresh("apply a plugin's plan")?;
    let applied = runtime::plugins::apply(
        &api.pool,
        &api.plugins,
        &api.http,
        &caller.actor(),
        caller.project_id(),
        &id,
        &body.fingerprint,
    )
    .await?;
    Ok(match applied {
        Applied::Installed(plugin) => (StatusCode::CREATED, Json(plugin)).into_response(),
        Applied::Updated(plugin) => Json(plugin).into_response(),
        Applied::Removed(name) => Json(json!({ "removed": name })).into_response(),
        Applied::Changed(plan) => {
            let body = json!({
                "error": {
                    "code": "changed",
                    "message": "the plugin's source plans another change now: show this plan and ask again",
                },
                "plan": plan,
            });
            (StatusCode::CONFLICT, Json(body)).into_response()
        }
        Applied::Gone(why) => ApiError::new(StatusCode::GONE, "gone", why).into_response(),
        Applied::GitMissing => git_missing().into_response(),
    })
}

async fn get_agent(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("agents:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let agent = agents::get(&**conn, caller.project_id(), &id).await?;
    Ok(Json(agent).into_response())
}

async fn revise_agent(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Path(id): Path<String>,
    Json(settings): Json<Settings>,
) -> Answer {
    caller.needs("agents:write")?;
    // Each call makes a new revision, so a retry must say it is one.
    let once = Once::new(&headers, "PUT", &uri, &settings);
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let agent = agents::revise(&tx, &caller.actor(), caller.project_id(), &id, settings).await?;
    let answer = once
        .keep(&tx, caller.project_id(), StatusCode::OK, &agent)
        .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(answer)
}

async fn agent_revisions(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("agents:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = agents::revisions(&**conn, caller.project_id(), &id).await?;
    Ok(Json(json!({ "revisions": list })).into_response())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RestoreRequest {
    revision: i32,
}

async fn restore_agent(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Path(id): Path<String>,
    Json(req): Json<RestoreRequest>,
) -> Answer {
    caller.needs("agents:write")?;
    let once = Once::new(&headers, "POST", &uri, &req);
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let agent =
        agents::restore(&tx, &caller.actor(), caller.project_id(), &id, req.revision).await?;
    let answer = once
        .keep(&tx, caller.project_id(), StatusCode::OK, &agent)
        .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(answer)
}

// Runs and holds (RFC 0001, step 3).

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RunRequest {
    agent_id: String,
    task: String,
    /// Labels for budgets and lists, such as `story:42`.
    #[serde(default)]
    labels: Vec<String>,
    /// A compute tier in place of the agent's own model.
    #[serde(default)]
    tier: Option<i16>,
    /// The most this run may spend.
    #[serde(default)]
    budget_usd: Option<f64>,
    /// Files given with the task (RFC 0022), each `{"upload": "<id>"}`.
    #[serde(default)]
    inputs: Vec<RunInput>,
    /// The piece of the agent's work it belongs to, such as `chat:42`
    /// (RFC 0035): runs on one lane run one at a time. None: a lane of
    /// its own.
    #[serde(default)]
    lane: Option<String>,
    /// How urgent its lane is when places are short: higher first.
    #[serde(default)]
    priority: Option<i16>,
    /// How long this run may go, in minutes, 1 to 240, in place of its
    /// agent's time limit (RFC 0039).
    #[serde(default)]
    run_minutes: Option<i64>,
    /// The run that starts this one (RFC 0041): the child carries its
    /// labels, is stopped with it and wakes its agent when it ends.
    #[serde(default)]
    parent_run_id: Option<String>,
    /// The tools it may call, of its agent's, in place of all of them
    /// (RFC 0043).
    #[serde(default)]
    tools: Option<Vec<String>>,
    /// The skills it is given, of its agent's (RFC 0043).
    #[serde(default)]
    skills: Option<Vec<String>>,
    /// Its own model, served by one of the project's profiles, in place
    /// of its agent's or a tier's (RFC 0048).
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    profile_id: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct RunInput {
    upload: String,
}

/// Asks for a run: queued for its session, or ended as refused with the
/// first hold's sentence. Either way the run is recorded and answered.
async fn request_run(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    uri: Uri,
    Json(req): Json<RunRequest>,
) -> Answer {
    caller.needs("runs:start")?;
    let once = Once::new(&headers, "POST", &uri, &req);
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    if let Some(first) = once.replay(&api, &tx, caller.project_id()).await? {
        return Ok(first);
    }
    let run = runs::request(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &req.agent_id,
        &req.task,
        &req.labels,
        &runs::Limits {
            tier: req.tier,
            budget_usd: req.budget_usd,
            run_minutes: req.run_minutes,
            tools: req.tools.clone(),
            skills: req.skills.clone(),
            model: req.model.clone(),
            profile_id: req.profile_id.clone(),
        },
        &req.inputs
            .iter()
            .map(|i| i.upload.clone())
            .collect::<Vec<_>>(),
        req.parent_run_id.as_deref(),
    )
    .await?;
    // Queued behind its lane and its limits (RFC 0035), and answered as it
    // now is.
    runtime::wakes::queue(&tx, &run, req.lane.as_deref(), req.priority).await?;
    let run = runs::get(&*tx, caller.project_id(), &run.id).await?;
    let answer = once
        .keep(&tx, caller.project_id(), StatusCode::CREATED, &run)
        .await?;
    tx.commit().await.map_err(Error::from)?;
    api.counters.runs_requested.fetch_add(1, Ordering::Relaxed);
    if run.outcome.as_deref() == Some(runtime::runs::outcome::BLOCKED) {
        api.counters.runs_blocked.fetch_add(1, Ordering::Relaxed);
    }
    Ok(answer)
}

#[derive(Deserialize)]
struct UploadQuery {
    name: String,
}

/// Uploads a file for an agent's next run (RFC 0022), the bytes the body
/// and its type `Content-Type`: kept in the agent's own folder, under
/// `Added/`.
async fn upload_for_agent(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Query(q): Query<UploadQuery>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Answer {
    caller.needs("runs:start")?;
    let kind = headers
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let upload = runtime::uploads::add(
        &api.pool,
        &api.broker,
        &caller.actor(),
        caller.project_id(),
        &id,
        &q.name,
        kind,
        body.to_vec(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(upload)).into_response())
}

#[derive(Deserialize)]
struct AddFileQuery {
    folder: String,
    name: String,
}

/// Adds a file to a folder of the project's files (RFC 0023), the bytes
/// the body; a taken name is numbered. A person's, or a key's with
/// `files:write`: adding a file gives no agent more than it may reach.
async fn upload_to_folder(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<AddFileQuery>,
    body: axum::body::Bytes,
) -> Answer {
    caller.needs("files:write")?;
    let file = runtime::uploads::add_to_folder(
        &api.pool,
        &api.broker,
        &caller.actor(),
        caller.project_id(),
        &q.folder,
        &q.name,
        body.to_vec(),
    )
    .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "path": file.path, "bytes": file.size })),
    )
        .into_response())
}

#[derive(Deserialize)]
struct FileTextQuery {
    path: String,
    /// One of its earlier copies, by the time it was kept (RFC 0034).
    #[serde(default)]
    version: Option<String>,
}

/// A text file's words (RFC 0029). A person's, or a key's with
/// `files:read`, or `files:write`: a key that may add to the files may
/// read them.
async fn file_text(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<FileTextQuery>,
) -> Answer {
    caller.needs_one_of(&["files:read", "files:write"])?;
    let file = match &q.version {
        Some(v) => {
            runtime::uploads::read_version(&api.pool, &api.broker, caller.project_id(), &q.path, v)
                .await?
        }
        None => {
            runtime::uploads::read_text(&api.pool, &api.broker, caller.project_id(), &q.path)
                .await?
        }
    };
    Ok(Json(file).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileVersionsQuery {
    path: String,
}

/// A text file's earlier copies, newest first (RFC 0034).
async fn file_versions(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<FileVersionsQuery>,
) -> Answer {
    caller.needs_one_of(&["files:read", "files:write"])?;
    let versions =
        runtime::uploads::versions(&api.pool, &api.broker, caller.project_id(), &q.path).await?;
    Ok(Json(json!({ "path": q.path, "versions": versions })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreFile {
    path: String,
    version: String,
}

/// Puts an earlier copy of a text file back, keeping what is there now as
/// a version (RFC 0034).
async fn restore_file(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<RestoreFile>,
) -> Answer {
    caller.needs("files:write")?;
    let file = runtime::uploads::restore(
        &api.pool,
        &api.broker,
        &caller.actor(),
        caller.project_id(),
        &req.path,
        &req.version,
    )
    .await?;
    Ok(
        Json(json!({ "path": file.path, "bytes": file.size, "modified": file.modified }))
            .into_response(),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MoveFile {
    from: String,
    to: String,
}

/// Moves a file with its earlier copies, as putting a note aside does
/// (RFC 0034); nothing is removed.
async fn move_file(State(api): State<Api>, caller: Caller, Json(req): Json<MoveFile>) -> Answer {
    caller.needs("files:write")?;
    let file = runtime::uploads::move_file(
        &api.pool,
        &api.broker,
        &caller.actor(),
        caller.project_id(),
        &req.from,
        &req.to,
    )
    .await?;
    Ok(
        Json(json!({ "path": file.path, "bytes": file.size, "modified": file.modified }))
            .into_response(),
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SaveFileText {
    path: String,
    text: String,
}

/// Saves a Markdown file a person wrote or changed (RFC 0029), making it
/// when it is not there; what was there is kept as a version.
async fn save_file_text(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<SaveFileText>,
) -> Answer {
    caller.needs("files:write")?;
    let file = runtime::uploads::save_text(
        &api.pool,
        &api.broker,
        &caller.actor(),
        caller.project_id(),
        &req.path,
        &req.text,
    )
    .await?;
    Ok(
        Json(json!({ "path": file.path, "bytes": file.size, "modified": file.modified }))
            .into_response(),
    )
}

/// A run's `n`th input, for its session to fetch before its sandbox
/// starts (RFC 0022): only with the run's own inputs token, and only while
/// the run is running.
async fn run_input(
    State(api): State<Api>,
    Path((id, n)): Path<(String, usize)>,
    headers: HeaderMap,
) -> Answer {
    let refused = || {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "this is not the run's inputs token".to_string(),
        )
    };
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
        .ok_or_else(refused)?;
    let (project_id, upload) = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        let row = conn
            .query_opt(
                "SELECT project_id::text FROM agent_runtime.runs
                 WHERE id::text = $1 AND inputs_token_hash = $2 AND status = 'running'",
                &[&id, &runtime::gateway::token_hash(token)],
            )
            .await
            .map_err(Error::from)?
            .ok_or_else(refused)?;
        let project_id: String = row.get(0);
        let given = runtime::uploads::of_run(&**conn, &id).await?;
        let upload = given
            .into_iter()
            .nth(n)
            .ok_or_else(|| Error::NotFound(format!("input {n} of run {id}")))?;
        (project_id, upload)
    };
    let bytes = runtime::uploads::input_bytes(&api.pool, &api.broker, &project_id, &upload).await?;
    Ok((
        [(axum::http::header::CONTENT_TYPE, upload.kind.clone())],
        bytes,
    )
        .into_response())
}

/// A run's `n`th skill file, for its session to fetch before its sandbox
/// starts (RFC 0040): with the same token as its inputs, only while the
/// run is running.
async fn run_skill(
    State(api): State<Api>,
    Path((id, n)): Path<(String, usize)>,
    headers: HeaderMap,
) -> Answer {
    let refused = || {
        ApiError::new(
            StatusCode::UNAUTHORIZED,
            "unauthenticated",
            "this is not the run's inputs token".to_string(),
        )
    };
    let token = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
        .ok_or_else(refused)?;
    let missing = || Error::NotFound(format!("skill file {n} of run {id}"));
    // Postgres counts an array's places from 1.
    let place = i32::try_from(n)
        .ok()
        .and_then(|n| n.checked_add(1))
        .ok_or_else(missing)?;
    let (project_id, stored) = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        let row = conn
            .query_opt(
                "SELECT project_id::text, skill_files[$3::int] FROM agent_runtime.runs
                 WHERE id::text = $1 AND inputs_token_hash = $2 AND status = 'running'",
                &[&id, &runtime::gateway::token_hash(token), &place],
            )
            .await
            .map_err(Error::from)?
            .ok_or_else(refused)?;
        let stored: Option<String> = row.get(1);
        let stored = stored.ok_or_else(missing)?;
        (row.get::<_, String>(0), stored)
    };
    let bytes = runtime::skills::bytes(&api.pool, Some(&api.broker), &project_id, &stored).await?;
    Ok((
        [(axum::http::header::CONTENT_TYPE, "application/octet-stream")],
        bytes,
    )
        .into_response())
}

#[derive(Deserialize)]
struct RunsQuery {
    agent_id: Option<String>,
    label: Option<String>,
    /// `queued`, `running` or `ended`.
    status: Option<String>,
    /// The children of this run (RFC 0041).
    parent_run_id: Option<String>,
    limit: Option<i64>,
}

async fn list_runs(State(api): State<Api>, caller: Caller, Query(q): Query<RunsQuery>) -> Answer {
    caller.needs("runs:read")?;
    if let Some(s) = q.status.as_deref()
        && !matches!(s, "queued" | "running" | "ended")
    {
        return Err(Error::Invalid("status is queued, running or ended".into()).into());
    }
    let conn = api.pool.get().await.map_err(Error::from)?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let mut list = runs::list_where(
        &**conn,
        caller.project_id(),
        q.agent_id.as_deref(),
        q.label.as_deref(),
        q.status.as_deref(),
        q.parent_run_id.as_deref(),
        limit,
    )
    .await?;
    if let Some(rt) = &api.wakes {
        runtime::limits::waiting(rt, &mut list).await?;
    }
    if !caller.reads_content() {
        list.iter_mut().for_each(withhold);
    }
    Ok(Json(json!({ "runs": list })).into_response())
}

async fn get_run(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("runs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut run = runs::get(&**conn, caller.project_id(), &id).await?;
    if let Some(rt) = &api.wakes {
        runtime::limits::waiting(rt, std::slice::from_mut(&mut run)).await?;
    }
    if !caller.reads_content() {
        withhold(&mut run);
    }
    Ok(Json(run).into_response())
}

/// A run as a viewer reads it: its task and answer, which may hold what
/// customers wrote, left empty (RFC 0061).
fn withhold(run: &mut runs::Run) {
    run.task.clear();
    run.answer.clear();
}

/// What a viewer is not shown of scheduled work (RFC 0061): the tasks it
/// asks for and the application's data, which may hold what customers
/// wrote, as a run's task may.
fn withhold_value(v: &mut Value, fields: &[&str]) {
    for f in fields {
        if let Some(slot) = v.get_mut(*f) {
            *slot = match slot {
                Value::String(_) => Value::String(String::new()),
                _ => Value::Null,
            };
        }
    }
}

/// Refuses a viewer what holds a run's words: its prompt, output and
/// session (RFC 0061).
fn reads_run_content(caller: &Caller) -> Result<(), ApiError> {
    if caller.reads_content() {
        Ok(())
    } else {
        Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            "your role, viewer, does not read runs' words: ask an admin".to_string(),
        ))
    }
}

async fn stop_run(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("runs:stop")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let run = runs::stop(&tx, &caller.actor(), caller.project_id(), &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(run).into_response())
}

/// Imports a run that ended elsewhere, with its ledger entries and tool
/// calls: 201 when new, 200 with the run kept when its id was imported
/// before.
async fn import_run(
    State(api): State<Api>,
    caller: Caller,
    Json(past): Json<runtime::imports::PastRun>,
) -> Answer {
    caller.needs("runs:import")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let done = runtime::imports::run(&tx, &caller.actor(), caller.project_id(), &past).await?;
    tx.commit().await.map_err(Error::from)?;
    let status = if done.new {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(done.run)).into_response())
}

/// Imports a record an agent kept elsewhere, written when it was: 201
/// when new, 200 with the record already there.
async fn import_memory(
    State(api): State<Api>,
    caller: Caller,
    Json(past): Json<memory::PastRecord>,
) -> Answer {
    caller.needs("memory:import")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let (record, created) = memory::import(&tx, &caller.actor(), caller.project_id(), past).await?;
    tx.commit().await.map_err(Error::from)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(record)).into_response())
}

async fn list_holds(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("holds:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = runs::holds(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "holds": list })).into_response())
}

/// Sets a hold. The kill switch, `stop_all`, also stops every run not yet
/// ended, in the same transaction.
async fn set_hold(State(api): State<Api>, caller: Caller, Json(req): Json<NewHold>) -> Answer {
    caller.needs("holds:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let hold = runs::set_hold(&tx, &caller.actor(), caller.project_id(), req).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::CREATED, Json(hold)).into_response())
}

// Budgets: what the project, a group, a member or a label may spend in a
// UTC day, week or month, checked at pre-flight like every hold.

async fn list_budgets(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("holds:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = budgets::list(&**conn, caller.project_id(), chrono::Utc::now()).await?;
    Ok(Json(json!({ "budgets": list })).into_response())
}

// Insights (RFC 0060): the project's totals by day and agent, for the
// console's Overview and any application's own charts.

#[derive(Deserialize)]
struct InsightsQuery {
    days: Option<i64>,
}

async fn get_insights(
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
async fn set_budget(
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

async fn remove_budget(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("holds:write")?;
    // Setup: an admin's, though operators set holds (RFC 0061).
    caller.role(people::Role::Admin, "remove budgets")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    budgets::remove(&tx, &caller.actor(), caller.project_id(), &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Clears a hold. Resuming every agent from the kill switch needs a
/// person's sign-in from the last minutes (RFC 0061): setting it does not,
/// since stopping is the safe way and must be quick.
async fn clear_hold(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("holds:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let kill_switch = runs::holds(&**conn, caller.project_id())
        .await?
        .iter()
        .any(|h| h.id == id && h.kind == "stop_all");
    if kill_switch {
        caller.fresh("resume every agent")?;
    }
    let tx = conn.transaction().await.map_err(Error::from)?;
    runs::clear_hold(&tx, &caller.actor(), caller.project_id(), &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

// The tool gateway's settings: the guardrail policy every call is checked
// against, and the secret webhook calls are signed with (RFC 0001, step 4).

async fn get_policy(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("policy:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    Ok(Json(gateway::policy(&**conn, caller.project_id()).await?).into_response())
}

/// The command rules a project's commands are decided by (RFC 0066): its
/// own, then agent-guard's defaults it did not replace.
async fn get_command_rules(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("policy:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let rules = gateway::command_rules(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "rules": rules })).into_response())
}

async fn set_policy(State(api): State<Api>, caller: Caller, Json(policy): Json<Value>) -> Answer {
    caller.needs("policy:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let policy = gateway::set_policy(&tx, &caller.actor(), caller.project_id(), &policy).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(policy).into_response())
}

// A project's settings as one document (RFC 0024): read whole, checked
// as a dry run, applied with the person's passkey in one transaction.

/// The scopes that read every section a key may read: holding all of them
/// passes for `settings:read`.
const SETTINGS_READS: &[&str] = &[
    "wakes:read",
    "policy:read",
    "memory:read",
    "agents:read",
    "connectors:read",
];

fn may_read_settings(caller: &Caller) -> Result<(), ApiError> {
    if let Caller::Key(key) = caller
        && SETTINGS_READS.iter().all(|s| key.allows(s))
    {
        return Ok(());
    }
    caller.needs("settings:read")
}

/// The broker's key names, to say which secrets a project has; none when
/// the broker cannot be asked, and the document says so.
async fn secret_names(api: &Api) -> Option<Vec<String>> {
    api.broker.status().await.ok().map(|s| s.names)
}

/// Reads the project's settings: every section, and `you` for a person.
/// Recorded as `settings.read`, so an application taking a project's
/// settings away shows in its chain.
async fn get_settings(State(api): State<Api>, caller: Caller) -> Answer {
    may_read_settings(&caller)?;
    let names = secret_names(&api).await;
    let person = match &caller {
        Caller::Person(p, _) => Some(p),
        Caller::Key(_) => None,
    };
    let reading = runtime::settings::Reading {
        project_id: caller.project_id(),
        person,
        secret_names: names.as_deref(),
        server: env!("CARGO_PKG_VERSION"),
    };
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let document = runtime::settings::read(&*tx, &reading).await?;
    audit::append(
        &tx,
        caller.project_id(),
        audit::Entry {
            actor: caller.actor(),
            action: "settings.read".into(),
            target_kind: "project".into(),
            target_id: caller.project_id().to_string(),
            data: String::new(),
        },
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(document).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DryRunQuery {
    #[serde(default)]
    dry_run: bool,
}

/// Says what a document would change, section by section, changing
/// nothing. Applying it is `/v1/settings/start` and `/finish`.
async fn check_settings(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<DryRunQuery>,
    Json(document): Json<Value>,
) -> Answer {
    let person = caller.person("check a settings document")?;
    if !q.dry_run {
        return Err(Error::Invalid(
            "a settings document is applied with /v1/settings/start and /finish, which take the person's passkey; PUT checks it with ?dry_run=true".into(),
        )
        .into());
    }
    let names = secret_names(&api).await;
    let reading = runtime::settings::Reading {
        project_id: &person.project_id,
        person: Some(person),
        secret_names: names.as_deref(),
        server: env!("CARGO_PKG_VERSION"),
    };
    let conn = api.pool.get().await.map_err(Error::from)?;
    let run = runtime::settings::dry_run(&**conn, &reading, &document).await?;
    Ok(Json(run).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartSettings {
    document: Value,
    sections: Vec<String>,
}

/// Starts the passkey assertion that applies the chosen sections of a
/// document, signed over their digest: a person's passkey session only.
async fn start_settings(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<StartSettings>,
) -> Answer {
    let (person, _) = caller.passkey_person("apply a settings document")?;
    caller.role(people::Role::Admin, "apply a settings document")?;
    runtime::settings::chosen(&req.document, &req.sections)?;
    let purpose = Purpose::Settings {
        digest: runtime::settings::digest(&req.document, &req.sections),
    };
    let conn = api.pool.get().await.map_err(Error::from)?;
    start_assertion(&api, &**conn, person.clone(), purpose).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FinishSettings {
    ceremony: String,
    credential: webauthn_rs::prelude::PublicKeyCredential,
    document: Value,
    sections: Vec<String>,
}

/// Checks the person's passkey over the same document and sections, and
/// applies them in one transaction, recorded as `settings.imported`.
async fn finish_settings(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<FinishSettings>,
) -> Answer {
    let (person, _) = caller.passkey_person("apply a settings document")?;
    caller.role(people::Role::Admin, "apply a settings document")?;
    let digest = runtime::settings::digest(&req.document, &req.sections);
    let purpose = Purpose::Settings {
        digest: digest.clone(),
    };
    let signed = api
        .passkeys
        .finish_sign_in(&req.ceremony, &req.credential, &purpose)?;
    if signed.person.id != person.id {
        return Err(Error::Forbidden("a person applies settings only as themselves".into()).into());
    }
    let stored = serde_json::to_value(&signed.passkey)
        .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    people::used_passkey(&tx, &signed.passkey_id, &stored).await?;
    let applied =
        runtime::settings::apply(&tx, &signed.person, &req.document, &req.sections).await?;
    tx.commit().await.map_err(Error::from)?;
    // Shifts put off under the old wake settings are asked about again.
    if applied.iter().any(|s| s == "wake")
        && let Some(shifts) = &api.wakes
    {
        runtime::wakes::recheck(shifts, &**conn, &signed.person.project_id).await?;
    }
    Ok(Json(json!({ "applied": applied, "digest": digest })).into_response())
}

/// A new webhook secret, shown once. Like a key, it is not kept with an
/// idempotency key: its answer holds a secret.
async fn new_webhook_secret(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("keys:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let secret = gateway::new_webhook_secret(&tx, &caller.actor(), caller.project_id()).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::CREATED, Json(json!({ "secret": secret }))).into_response())
}

// Proposals: tool calls waiting for a person (RFC 0001, Proposals). Only a
// person's passkey decides one. A key may list them and relay a person's
// passkey from the application's own page; the decision is that person's.

#[derive(Deserialize)]
struct ProposalsQuery {
    status: Option<String>,
    limit: Option<i64>,
}

async fn list_proposals(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<ProposalsQuery>,
) -> Answer {
    caller.needs("approvals:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let list = proposals::list(&**conn, caller.project_id(), q.status.as_deref(), limit).await?;
    Ok(Json(json!({ "approvals": list })).into_response())
}

async fn get_proposal(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("approvals:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    Ok(Json(proposals::get(&**conn, caller.project_id(), &id).await?).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartDecision {
    /// Who decides; a person's own session may leave it out.
    #[serde(default)]
    person_id: Option<String>,
    /// `approve` or `decline`.
    decision: String,
}

fn approves(decision: &str) -> Result<bool, Error> {
    match decision {
        "approve" => Ok(true),
        "decline" => Ok(false),
        _ => Err(Error::Invalid("a decision is approve or decline".into())),
    }
}

/// Starts the passkey assertion that decides a proposal: for one person,
/// one proposal and one decision. A signed-in person decides only as
/// themselves.
async fn start_decision(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<StartDecision>,
) -> Answer {
    caller.needs("approvals:read")?;
    let approve = approves(&req.decision)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let person = asked_person(&**conn, &caller, req.person_id).await?;
    may_decide(&person)?;
    let proposal = proposals::get(&**conn, caller.project_id(), &id).await?;
    proposals::check_decider(&**conn, &person, &proposal).await?;
    let purpose = Purpose::Decide {
        proposal_id: proposal.id,
        approve,
    };
    start_assertion(&api, &**conn, person, purpose).await
}

/// The person a passkey assertion is asked of: a signed-in person is asked
/// only as themselves; a key names the person of its project.
/// Refuses a viewer deciding a proposal: deciding is an operator's or an
/// admin's (RFC 0061). Checked on the person who decides, who signs with
/// their passkey when the caller is a key.
fn may_decide(person: &Person) -> Result<(), ApiError> {
    if person.role == people::Role::Viewer {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "forbidden",
            format!(
                "{}'s role, viewer, may not decide approvals: it needs an operator or an admin",
                person.name
            ),
        ));
    }
    Ok(())
}

async fn asked_person<C: tokio_postgres::GenericClient>(
    c: &C,
    caller: &Caller,
    person_id: Option<String>,
) -> Result<Person, ApiError> {
    let person_id = match (caller, person_id) {
        (Caller::Person(me, _), None) => me.id.clone(),
        (Caller::Person(me, _), Some(other)) if other != me.id => {
            return Err(Error::Forbidden("a person decides only as themselves".into()).into());
        }
        (_, Some(person_id)) => person_id,
        (Caller::Key(_), None) => {
            return Err(Error::Invalid("name the person_id who decides".into()).into());
        }
    };
    let person = people::get(c, &person_id).await?;
    if person.project_id != caller.project_id() {
        return Err(Error::NotFound(format!("person {person_id}")).into());
    }
    Ok(person)
}

/// Starts an assertion of one of `person`'s passkeys for `purpose`:
/// answers the ceremony's id and the browser's options.
async fn start_assertion<C: tokio_postgres::GenericClient>(
    api: &Api,
    c: &C,
    person: Person,
    purpose: Purpose,
) -> Answer {
    let mut passkeys = Vec::new();
    for stored in people::passkeys(c, &person.id).await? {
        let passkey = serde_json::from_value(stored.credential)
            .map_err(|e| Error::Invalid(format!("a stored passkey: {e}")))?;
        passkeys.push((stored.id, passkey));
    }
    let (ceremony, options) = api.passkeys.start_sign_in(person, passkeys, purpose)?;
    Ok(Json(json!({ "ceremony": ceremony, "options": options })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FinishDecision {
    ceremony: String,
    credential: webauthn_rs::prelude::PublicKeyCredential,
    decision: String,
}

/// Checks the person's passkey assertion and records their decision; an
/// approved proposal is then done. Answers the proposal as it then is.
async fn finish_decision(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<FinishDecision>,
) -> Answer {
    caller.needs("approvals:read")?;
    let approve = approves(&req.decision)?;
    let purpose = Purpose::Decide {
        proposal_id: id.clone(),
        approve,
    };
    let signed = api
        .passkeys
        .finish_sign_in(&req.ceremony, &req.credential, &purpose)?;
    if signed.person.project_id != caller.project_id() {
        return Err(Error::NotFound(format!("approval {id}")).into());
    }
    may_decide(&signed.person)?;
    let stored = serde_json::to_value(&signed.passkey)
        .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    people::used_passkey(&tx, &signed.passkey_id, &stored).await?;
    let decided =
        proposals::decide(&tx, &signed.person, &id, approve, proposals::With::Passkey).await?;
    tx.commit().await.map_err(Error::from)?;
    let answer = if approve {
        proposals::carry_out(
            &api.pool,
            &api.http,
            &api.broker,
            caller.project_id(),
            &decided.id,
        )
        .await?
    } else {
        decided
    };
    Ok(Json(answer).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionDecision {
    /// `approve` or `decline`.
    decision: String,
}

/// Decides a proposal of a tool that decides with a session (RFC 0011),
/// as the signed-in person, a device's session included. A tool that
/// decides with a passkey is refused with `passkey`, so the application
/// can ask for the ceremony instead. An approved proposal is then done.
async fn decide_proposal(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<SessionDecision>,
) -> Answer {
    let approve = approves(&req.decision)?;
    let Caller::Person(person, session) = &caller else {
        return Err(Error::Forbidden(
            "only a signed-in person may decide, never an API key".into(),
        )
        .into());
    };
    may_decide(person)?;
    let with = if session.device {
        proposals::With::Device
    } else {
        proposals::With::Session
    };
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let proposal = proposals::get(&*tx, &person.project_id, &id).await?;
    if agents::decide_with(&*tx, &person.project_id, &proposal.tool).await?
        == agents::DecideWith::Passkey
    {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "passkey",
            format!(
                "{} is decided with a passkey: use /decide/start and /decide/finish",
                proposal.tool
            ),
        ));
    }
    let decided = proposals::decide(&tx, person, &id, approve, with).await?;
    tx.commit().await.map_err(Error::from)?;
    let answer = if approve {
        proposals::carry_out(
            &api.pool,
            &api.http,
            &api.broker,
            caller.project_id(),
            &decided.id,
        )
        .await?
    } else {
        decided
    };
    Ok(Json(answer).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecideWithInput {
    /// `passkey` or `session`.
    decide_with: String,
}

/// Raises how a tool's proposals are decided to a passkey (RFC 0011): it
/// only asks more, so a person's session or a key may. Lowering it is
/// refused with `passkey`: it takes the ceremony.
async fn raise_decide_with(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(req): Json<DecideWithInput>,
) -> Answer {
    caller.needs("agents:write")?;
    if agents::DecideWith::parse(&req.decide_with)? != agents::DecideWith::Passkey {
        return Err(ApiError::new(
            StatusCode::FORBIDDEN,
            "passkey",
            format!(
                "deciding {name} without a passkey takes the person's passkey: use /decide-with/start and /finish"
            ),
        ));
    }
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let tool = agents::set_decide_with(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &name,
        agents::DecideWith::Passkey,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(tool).into_response())
}

/// Starts the passkey assertion that sets how a tool's proposals are
/// decided (RFC 0011), by a person with a passkey's session whose grade
/// may decide the tool: never a device's session or a key.
async fn start_lowering(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(req): Json<DecideWithInput>,
) -> Answer {
    let (person, _) = caller.passkey_person("set how a tool is decided")?;
    caller.role(people::Role::Admin, "set how a tool is decided")?;
    let decide_with = agents::DecideWith::parse(&req.decide_with)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    if !agents::tools(&**conn, &person.project_id)
        .await?
        .iter()
        .any(|t| t.name == name)
    {
        return Err(Error::NotFound(format!("a tool {name}")).into());
    }
    proposals::may_decide(&**conn, person, &name).await?;
    let purpose = Purpose::DecideWith {
        tool: name,
        decide_with: decide_with.as_str().to_string(),
    };
    start_assertion(&api, &**conn, person.clone(), purpose).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FinishLowering {
    ceremony: String,
    credential: webauthn_rs::prelude::PublicKeyCredential,
    decide_with: String,
}

/// Checks the person's passkey assertion and sets how the tool's
/// proposals are decided, as `tool.decide_with_set` by that person.
async fn finish_lowering(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(req): Json<FinishLowering>,
) -> Answer {
    let (person, _) = caller.passkey_person("set how a tool is decided")?;
    caller.role(people::Role::Admin, "set how a tool is decided")?;
    let decide_with = agents::DecideWith::parse(&req.decide_with)?;
    let purpose = Purpose::DecideWith {
        tool: name.clone(),
        decide_with: decide_with.as_str().to_string(),
    };
    let signed = api
        .passkeys
        .finish_sign_in(&req.ceremony, &req.credential, &purpose)?;
    if signed.person.id != person.id {
        return Err(Error::Forbidden("a person sets this only as themselves".into()).into());
    }
    let stored = serde_json::to_value(&signed.passkey)
        .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    people::used_passkey(&tx, &signed.passkey_id, &stored).await?;
    proposals::may_decide(&*tx, &signed.person, &name).await?;
    let tool = agents::set_decide_with(
        &tx,
        &signed.person.actor(),
        &signed.person.project_id,
        &name,
        decide_with,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(tool).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StartConfirm {
    /// Who confirms; a person's own session may leave it out.
    #[serde(default)]
    person_id: Option<String>,
    /// The words the person confirms, as the application shows them.
    what: String,
}

/// Starts a passkey assertion that confirms the application's own words
/// (RFC 0011), for a person's session or a key naming the person.
async fn start_confirm(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<StartConfirm>,
) -> Answer {
    caller.needs("approvals:read")?;
    people::check_confirm(&req.what)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let person = asked_person(&**conn, &caller, req.person_id).await?;
    start_assertion(&api, &**conn, person, Purpose::Confirm { what: req.what }).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FinishConfirm {
    ceremony: String,
    credential: webauthn_rs::prelude::PublicKeyCredential,
    what: String,
}

/// Checks the person's passkey assertion over the same words and answers
/// what was confirmed, recorded as `person.confirmed`.
async fn finish_confirm(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<FinishConfirm>,
) -> Answer {
    caller.needs("approvals:read")?;
    let purpose = Purpose::Confirm {
        what: req.what.clone(),
    };
    let signed = api
        .passkeys
        .finish_sign_in(&req.ceremony, &req.credential, &purpose)?;
    if signed.person.project_id != caller.project_id() {
        return Err(Error::NotFound("this ceremony".into()).into());
    }
    if let Caller::Person(me, _) = &caller
        && me.id != signed.person.id
    {
        return Err(Error::Forbidden("a person confirms only as themselves".into()).into());
    }
    let stored = serde_json::to_value(&signed.passkey)
        .map_err(|e| Error::Invalid(format!("passkey: {e}")))?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    people::used_passkey(&tx, &signed.passkey_id, &stored).await?;
    let confirmed = people::confirmed(&tx, &signed.person, &req.what).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(confirmed).into_response())
}

// Connectors: the outside services whose actions are tools (RFC 0002), set
// up in a project as named connections (RFC 0009). Their keys go from a
// person, through the server, to the broker, which keeps them; the server
// keeps no key and logs none. The `/v1/connectors/{name}/...` routes mean
// the connection named as the connector; `/v1/connections/{name}/...` any.

/// Whether the project has set each key a connection needs, by the store's
/// names; `None` when the broker could not be read.
fn secret_states(
    project_id: &str,
    connection: &str,
    c: &runtime::connectors::Connector,
    names: &Option<Vec<String>>,
) -> Vec<Value> {
    c.secrets
        .iter()
        .map(|s| {
            let name = runtime::connectors::stored_secret_name(project_id, connection, &c.name, s);
            let set = names.as_ref().map(|n| n.contains(&name));
            json!({ "name": s, "set": set })
        })
        .collect()
}

/// A connection's settings with the project's values.
async fn setting_states(
    conn: &deadpool_postgres::Object,
    project_id: &str,
    connection: &str,
    c: &runtime::connectors::Connector,
) -> Result<Vec<Value>, Error> {
    let values = runtime::connectors::settings_of(&***conn, project_id, connection, c).await?;
    Ok(c.settings
        .iter()
        .map(|s| {
            json!({ "name": s.name, "description": s.description, "required": s.required,
                    "default": s.default, "sends_key": s.sends_key, "value": values.get(&s.name) })
        })
        .collect())
}

/// The broker's store, as the lists tell it.
fn store_state(status: &Result<runtime::broker::StoreStatus, String>) -> Value {
    match status {
        Ok(s) => json!({ "status": s.status, "detail": s.detail, "describe": s.describe,
                         "writable": s.writable }),
        Err(why) => json!({ "status": "down", "detail": why }),
    }
}

/// Every connector, and whether the project has set each key it needs on
/// the connection named as it. When the broker cannot be reached, `set` is
/// null and `store` says why.
async fn list_connectors(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("connectors:read")?;
    let status = api.broker.status().await;
    let names = status.as_ref().map(|s| s.names.clone()).ok();
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut connectors: Vec<Value> = Vec::new();
    for c in runtime::connectors::all() {
        let secrets = secret_states(caller.project_id(), &c.name, &c, &names);
        let settings = setting_states(&conn, caller.project_id(), &c.name, &c).await?;
        connectors.push(json!({
            "name": c.name, "title": c.title, "category": c.category, "hosts": c.hosts, "actions": c.actions,
            "limits": c.limits, "secrets": secrets, "one_key": c.one_key, "settings": settings,
            "signs_in": signs_in(&c.name),
        }));
    }
    Ok(Json(json!({ "connectors": connectors, "store": store_state(&status) })).into_response())
}

/// The project's connections, each with its connector, the tools its
/// actions are, which keys are set and its settings.
async fn list_connections(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("connectors:read")?;
    let status = api.broker.status().await;
    let names = status.as_ref().map(|s| s.names.clone()).ok();
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut out: Vec<Value> = Vec::new();
    let lapsed = runtime::upkeep::lapsed(&**conn, caller.project_id()).await?;
    for k in runtime::connectors::connections(&**conn, caller.project_id()).await? {
        let c = runtime::connectors::find_in(&**conn, caller.project_id(), &k.connector).await?;
        let tools: Vec<String> = c
            .actions
            .iter()
            .map(|a| runtime::connectors::tool_name(&k.name, a))
            .collect();
        let application_actions =
            runtime::connectors::application_actions(&**conn, caller.project_id(), &k.name).await?;
        let actions: Vec<Value> = c
            .actions
            .iter()
            .map(|a| {
                json!({
                    "tool": runtime::connectors::tool_name(&k.name, a),
                    "about": a.about, "level": a.level, "ask_first": a.needs_approval, "outside": a.outside,
                    "public": a.public,
                })
            })
            .collect();
        out.push(json!({
            "name": k.name, "connector": c.name, "title": c.title, "category": c.category, "tools": tools,
            "actions": actions, "keys_from": k.keys_from, "signs_in": signs_in(&c.name),
            "secrets": secret_states(caller.project_id(), k.keys(), &c, &names),
            "settings": setting_states(&conn, caller.project_id(), &k.name, &c).await?,
            "application_actions": application_actions,
            "application_needs_approval": c
                .actions
                .iter()
                .filter(|a| a.needs_approval && application_actions.contains(&a.name.to_string()))
                .map(|a| a.name.clone())
                .collect::<Vec<_>>(),
            "sign_in_lapsed": lapsed_of(&lapsed, k.keys()),
        }));
    }
    Ok(Json(json!({ "connections": out, "store": store_state(&status) })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewConnection {
    connector: String,
    name: String,
    /// The connection whose keys it uses, of the same connector (RFC 0017).
    #[serde(default)]
    keys_from: Option<String>,
}

async fn list_project_connectors(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("connectors:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let all = runtime::project_connectors::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "connectors": all })).into_response())
}

#[derive(Deserialize)]
struct VersionQuery {
    version: Option<i32>,
}

async fn get_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Query(q): Query<VersionQuery>,
) -> Answer {
    caller.needs("connectors:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let v = runtime::project_connectors::version(&**conn, caller.project_id(), &name, q.version)
        .await?;
    Ok(Json(v).into_response())
}

/// A project's own connector, its first version (RFC 0070): any member
/// who may change connectors drafts one; it waits for an admin.
async fn add_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Json(body): Json<runtime::project_connectors::Save>,
) -> Answer {
    caller.needs("connectors:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let v =
        runtime::project_connectors::save(&tx, &caller.actor(), caller.project_id(), None, &body)
            .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::CREATED, Json(v)).into_response())
}

/// The most bytes of a request to draft a connector: an API description
/// as JSON, which for a large service runs to megabytes.
const DRAFT_REQUEST_BYTES: usize = 16 << 20;

/// A connector drafted from the API description the request carries, as
/// `fella connectors draft` drafts one, and checked as a save is. Nothing
/// is kept, and no address is fetched.
async fn draft_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Json(body): Json<runtime::project_connectors::DraftFrom>,
) -> Answer {
    caller.needs("connectors:write")?;
    let drafted = runtime::project_connectors::draft(&body, api.directory.as_ref()).await?;
    Ok(Json(drafted).into_response())
}

/// A new version of a project's connector, which waits for an admin while
/// the version approved before stays in use.
async fn save_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(body): Json<runtime::project_connectors::Save>,
) -> Answer {
    caller.needs("connectors:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let v = runtime::project_connectors::save(
        &tx,
        &caller.actor(),
        caller.project_id(),
        Some(&name),
        &body,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(v).into_response())
}

#[derive(Deserialize)]
struct ApproveIn {
    version: i32,
    digest: String,
}

/// Approves a version of a project's connector: an admin's alone, with a
/// passkey's session from a recent sign-in, as approving says where the
/// connection's key may be sent, as a setting that sends the key does.
async fn approve_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(body): Json<ApproveIn>,
) -> Answer {
    let what = "approve a project's connector";
    let person = caller.passkey_person(what).map(|(p, _)| p)?;
    caller.role(people::Role::Admin, what)?;
    caller.fresh(what)?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let v = runtime::project_connectors::approve(
        &tx,
        &person.actor(),
        &person.project_id,
        &name,
        body.version,
        &body.digest,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(v).into_response())
}

/// Removes a project's connector, every version: an admin's alone.
async fn remove_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    let what = "remove a project's connector";
    let person = caller.passkey_person(what).map(|(p, _)| p)?;
    caller.role(people::Role::Admin, what)?;
    // Its keys first, as for a connection: a connector that is gone must
    // leave none behind.
    let secrets = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::project_connectors::refuse_while_connected(&**conn, &person.project_id, &name)
            .await?;
        runtime::project_connectors::secrets(&**conn, &person.project_id, &name).await?
    };
    let names = api.broker.status().await.map_err(broker_error)?.names;
    for secret in &secrets {
        let stored = runtime::connectors::secret_name(&person.project_id, &name, secret);
        if names.contains(&stored) {
            api.broker.remove(&stored).await.map_err(broker_error)?;
        }
    }
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::project_connectors::remove(&tx, &person.actor(), &person.project_id, &name).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Sets up a connector again under a name of its own: a person's alone.
async fn add_connection(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<NewConnection>,
) -> Answer {
    let person = caller.passkey_person("add a connection").map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "add a connection")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let added = runtime::connectors::add_connection(
        &tx,
        &person.actor(),
        &person.project_id,
        &req.connector,
        &req.name,
        req.keys_from.as_deref(),
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::CREATED, Json(added)).into_response())
}

/// Removes an added connection with its keys and its tools: a person's
/// alone. A connector's own connection stays.
async fn remove_connection(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    let person = caller
        .passkey_person("remove a connection")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "remove a connection")?;
    let (k, c) = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::connectors::connection(&**conn, &person.project_id, &name).await?
    };
    if k.name == c.name {
        return Err(Error::Invalid(format!(
            "{name} is the connector's own connection and stays; remove its keys instead"
        ))
        .into());
    }
    // The keys first: a connection that is gone must leave none behind.
    let names = api.broker.status().await.map_err(broker_error)?.names;
    // Keys it only used are another connection's, and stay (RFC 0017).
    let own = if k.keys_from.is_some() {
        &[][..]
    } else {
        &c.secrets[..]
    };
    for secret in own {
        // A model provider's key is the project's, shared with other
        // connectors: it stays.
        if runtime::connectors::key_connection(&name, &c.name, secret) != name {
            continue;
        }
        let stored = runtime::connectors::secret_name(&person.project_id, &name, secret);
        if names.contains(&stored) {
            api.broker.remove(&stored).await.map_err(broker_error)?;
            record_secret(&api, person, "secret.removed", &k, secret, json!({})).await?;
        }
    }
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::connectors::remove_connection(&tx, &person.actor(), &person.project_id, &name).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ApplicationActions {
    actions: Vec<String>,
}

/// Sets the actions of a connection that applications may call with their
/// API keys: a person's alone, so a key that leaks reaches only what a
/// person allowed.
async fn set_application_actions(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(req): Json<ApplicationActions>,
) -> Answer {
    let person = caller
        .passkey_person("allow applications to call a connection's actions")
        .map(|(p, _)| p)?;
    caller.role(
        people::Role::Admin,
        "allow applications to call a connection's actions",
    )?;
    let (k, c) = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::connectors::connection(&**conn, &person.project_id, &name).await?
    };
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let list = runtime::connectors::set_application_actions(
        &tx,
        &person.actor(),
        &person.project_id,
        &k.name,
        &c,
        &req.actions,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "actions": list })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KnowledgePlaceReq {
    place: String,
}

/// The project's knowledge store (RFC 0020): its folder connection, how
/// many files and passages are indexed, and when the folder was last asked.
async fn knowledge_store(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let store = runtime::knowledge::store(&**conn, caller.project_id()).await?;
    Ok(Json(store).into_response())
}

/// Keeps the store in a folder connection: a person's, with a passkey.
async fn set_knowledge_place(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<KnowledgePlaceReq>,
) -> Answer {
    let person = caller
        .passkey_person("choose where the knowledge store is kept")
        .map(|(p, _)| p)?;
    caller.role(
        people::Role::Admin,
        "choose where the knowledge store is kept",
    )?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    // A bucket is reached once before it is chosen, so a wrong key, name
    // or prefix is told now, not at the first upload (RFC 0072).
    if runtime::knowledge::is_bucket(&**conn, &person.project_id, &req.place).await? {
        api.broker
            .knowledge_check(&runtime::broker::KnowledgePlace {
                project_id: person.project_id.clone(),
                place: req.place.clone(),
            })
            .await
            .map_err(|why| Error::Invalid(format!("the bucket could not be reached: {why}")))?;
    }
    let tx = conn.transaction().await.map_err(Error::from)?;
    let store =
        runtime::knowledge::set_place(&tx, &person.actor(), &person.project_id, &req.place).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(store).into_response())
}

/// Forgets the index, built again from the files at the next use.
async fn rebuild_knowledge(State(api): State<Api>, caller: Caller) -> Answer {
    let person = caller.person("rebuild the knowledge index")?;
    caller.role(people::Role::Operator, "rebuild the knowledge index")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::knowledge::rebuild(&tx, &person.actor(), &person.project_id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// An agent's core notes (RFC 0014 step 3).
async fn agent_core_notes(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    runtime::agents::get(&**conn, caller.project_id(), &id).await?;
    let notes = runtime::core_notes::of(&**conn, caller.project_id(), &id).await?;
    Ok(Json(notes).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CoreNotesReq {
    text: String,
}

/// The project's notes, given to every run of every agent (RFC 0031).
async fn project_notes(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("project:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let notes = runtime::core_notes::project(&**conn, caller.project_id()).await?;
    Ok(Json(notes).into_response())
}

/// Replaces the project's notes: a person's alone, as every agent is told
/// them.
async fn set_project_notes(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<CoreNotesReq>,
) -> Answer {
    let person = caller
        .passkey_person("change the project's notes")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Operator, "change the project's notes")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let notes =
        runtime::core_notes::set_project(&tx, &person.actor(), &person.project_id, &req.text)
            .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(notes).into_response())
}

/// Replaces an agent's core notes: a person's, as what every run of the
/// agent is told is a person's to say.
async fn set_agent_core_notes(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<CoreNotesReq>,
) -> Answer {
    let person = caller
        .passkey_person("change an agent's core notes")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Operator, "change an agent's core notes")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let notes =
        runtime::core_notes::set(&tx, &person.actor(), &person.project_id, &id, &req.text).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(notes).into_response())
}

#[derive(Deserialize)]
struct FolderQuery {
    #[serde(default)]
    folder: String,
}

/// What a folder of the project's files holds (RFC 0023), the folder asked
/// what changed first, as an agent's use would. `note` says why the
/// folder could not be asked, when it could not.
async fn list_files(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<FolderQuery>,
) -> Answer {
    caller.needs_one_of(&["files:read", "files:write"])?;
    let note = runtime::knowledge::refresh(&api.pool, &api.broker, caller.project_id())
        .await?
        .err();
    let conn = api.pool.get().await.map_err(Error::from)?;
    let listing = runtime::files::listing(&**conn, caller.project_id(), &q.folder).await?;
    let mut answer = serde_json::to_value(listing).map_err(|e| Error::Invalid(e.to_string()))?;
    answer["note"] = json!(note);
    Ok(Json(answer).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FolderReq {
    folder: String,
}

/// Records a folder, so it is listed and shared before it holds a file.
async fn make_file_folder(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<FolderReq>,
) -> Answer {
    let person = caller.person("make a folder")?;
    caller.role(people::Role::Operator, "make a folder")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let folder =
        runtime::files::make_folder(&tx, &person.actor(), &person.project_id, &req.folder).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::CREATED, Json(json!({ "folder": folder }))).into_response())
}

/// A folder's shares, its own and those it takes from above.
async fn file_sharing(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<FolderQuery>,
) -> Answer {
    caller.needs_one_of(&["files:read", "files:write"])?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let sharing = runtime::files::sharing(&**conn, caller.project_id(), &q.folder).await?;
    Ok(Json(sharing).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ShareReq {
    folder: String,
    member: runtime::files::Member,
    /// None takes the member's share away.
    role: Option<runtime::files::Role>,
}

/// Gives a member a role on a folder, or takes it away: a person's, with a
/// passkey, as what an agent may reach is the person's to say.
async fn share_files(State(api): State<Api>, caller: Caller, Json(req): Json<ShareReq>) -> Answer {
    let person = caller.passkey_person("share a folder").map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "share a folder")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let sharing = runtime::files::share(
        &tx,
        &person.actor(),
        &person.project_id,
        &req.folder,
        &req.member,
        req.role,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(sharing).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RestrictReq {
    folder: String,
    restricted: bool,
}

/// Restricts a folder or opens it again: a person's, with a passkey.
async fn restrict_files(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<RestrictReq>,
) -> Answer {
    let person = caller.passkey_person("restrict a folder").map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "restrict a folder")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let sharing = runtime::files::restrict(
        &tx,
        &person.actor(),
        &person.project_id,
        &req.folder,
        req.restricted,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(sharing).into_response())
}

/// Every folder an agent reaches and how: its own, and each share naming
/// it, a group it is in, or everyone.
async fn agent_files(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs_one_of(&["files:read", "files:write"])?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    runtime::agents::get(&**conn, caller.project_id(), &id).await?;
    let reach = runtime::files::reach(&**conn, caller.project_id(), &id).await?;
    Ok(Json(json!({ "folders": reach })).into_response())
}

/// The areas of the knowledge store an agent was given.
async fn agent_knowledge_areas(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    runtime::agents::get(&**conn, caller.project_id(), &id).await?;
    let areas = runtime::knowledge::areas(&**conn, caller.project_id(), &id).await?;
    Ok(Json(json!({ "areas": areas })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KnowledgeAreasReq {
    areas: Vec<runtime::knowledge::Area>,
}

/// Gives an agent exactly these areas: a person's, with a passkey, as
/// what an agent may read and change is the person's to say.
async fn set_agent_knowledge_areas(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<KnowledgeAreasReq>,
) -> Answer {
    let person = caller
        .passkey_person("give an agent parts of the knowledge store")
        .map(|(p, _)| p)?;
    caller.role(
        people::Role::Admin,
        "give an agent parts of the knowledge store",
    )?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let areas =
        runtime::knowledge::set_areas(&tx, &person.actor(), &person.project_id, &id, &req.areas)
            .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "areas": areas })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectorCall {
    action: String,
    #[serde(default)]
    input: Value,
    /// Check everything and do nothing (RFC 0027).
    #[serde(default)]
    dry_run: bool,
    /// Ask a person to approve the call, which is then done (RFC 0027).
    #[serde(default)]
    request_approval: bool,
}

/// An application's call of a connection's action, with its API key: only
/// an action a person allowed. The answer is the action's own. With
/// `dry_run` it is checked and not made; with `request_approval` it waits
/// for a person's approval, the only way to an action that needs approval.
async fn call_connection(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(req): Json<ConnectorCall>,
) -> Answer {
    caller.needs("connectors:call")?;
    let outcome = if req.dry_run {
        runtime::connectors::dry_run(
            &api.pool,
            &caller.actor(),
            caller.project_id(),
            &name,
            &req.action,
            req.input,
            req.request_approval,
        )
        .await
        .map(|answer| (StatusCode::OK, answer))
    } else if req.request_approval {
        runtime::connectors::propose(
            &api.pool,
            &caller.actor(),
            caller.project_id(),
            &name,
            &req.action,
            req.input,
        )
        .await
        // 202: accepted, and waiting for a person.
        .map(|made| (StatusCode::ACCEPTED, json!(made)))
    } else {
        runtime::connectors::call(
            &api.pool,
            &api.broker,
            &caller.actor(),
            caller.project_id(),
            &name,
            &req.action,
            req.input,
        )
        .await
        .map(|answer| (StatusCode::OK, answer))
    };
    match outcome {
        Ok((status, answer)) => Ok((status, Json(answer)).into_response()),
        Err(runtime::connectors::CallError::Refused(e)) => Err(e.into()),
        Err(runtime::connectors::CallError::OverLimit(why)) => {
            Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "limit", why))
        }
        Err(runtime::connectors::CallError::Failed(why)) => Err(broker_error(why)),
    }
}

/// Subscribes to a kind of event on a connection (RFC 0028): 201 for a
/// new subscription, 200 for one that already existed. A webhook's address
/// is in the answer once.
async fn subscribe_events(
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

async fn list_event_subscriptions(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    caller.needs("connection_events:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let found = connection_events::subscriptions(&**conn, caller.project_id(), &name).await?;
    Ok(Json(json!({ "subscriptions": found })).into_response())
}

async fn unsubscribe_events(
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
struct EventsQuery {
    /// The cursor to read after; none reads from the start.
    #[serde(default)]
    after: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
}

/// A connection's events after a cursor, oldest first.
async fn connection_events_page(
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
async fn receive_hook(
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

/// The connection `name` and its connector's manifest. Under
/// `/v1/connectors`, `name` must be a connector's own: the connection
/// named as it.
async fn named_connection(
    api: &Api,
    project_id: &str,
    matched: &MatchedPath,
    name: &str,
) -> Result<
    (
        runtime::connectors::Connection,
        runtime::connectors::Connector,
    ),
    Error,
> {
    if matched.as_str().starts_with("/v1/connectors/") {
        let c = {
            let conn = api.pool.get().await?;
            runtime::connectors::find_in(&**conn, project_id, name).await?
        };
        let k = runtime::connectors::Connection {
            name: name.into(),
            connector: c.name.clone(),
            keys_from: None,
        };
        return Ok((k, c));
    }
    let conn = api.pool.get().await?;
    runtime::connectors::connection(&**conn, project_id, name).await
}

/// Sets a connection's settings in the project: none is a secret.
async fn set_connector_settings(
    State(api): State<Api>,
    caller: Caller,
    matched: MatchedPath,
    Path(name): Path<String>,
    Json(settings): Json<serde_json::Map<String, Value>>,
) -> Answer {
    caller.needs("connectors:write")?;
    let (k, c) = named_connection(&api, caller.project_id(), &matched, &name).await?;
    // A setting that says where the key is sent, or keeps actions to a
    // place, is a person's to change. Settings are replaced as a whole, so
    // one sent as it is stays anyone's with the scope.
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let now = runtime::connectors::settings_of(&**conn, caller.project_id(), &k.name, &c).await?;
    if c.settings
        .iter()
        .filter(|s| s.sends_key || s.guards)
        .any(|s| {
            let value = |m: &serde_json::Map<String, Value>| {
                m.get(&s.name)
                    .and_then(Value::as_str)
                    .or(s.default.as_deref())
                    .map(String::from)
            };
            value(&settings) != value(&now)
        })
    {
        caller
            .passkey_person(
                "change where a connection's key is sent, or the place its actions are kept to",
            )
            .map(|(p, _)| p)?;
        caller.fresh("change where a key is sent")?;
    }
    let tx = conn.transaction().await.map_err(Error::from)?;
    let set = runtime::connectors::set_settings(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &k.name,
        &c,
        &settings,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(set).into_response())
}

/// The store's name of `secret`, a key the connection needs.
fn connection_secret(
    project_id: &str,
    k: &runtime::connectors::Connection,
    c: &runtime::connectors::Connector,
    secret: &str,
) -> Result<String, Error> {
    if !c.secrets.iter().any(|s| s == secret) {
        return Err(Error::NotFound(format!("{} has no key {secret}", k.name)));
    }
    Ok(runtime::connectors::stored_secret_name(
        project_id,
        k.keys(),
        &c.name,
        secret,
    ))
}

/// Refuses to change a key a connection only uses: it is another
/// connection's, set or removed there (RFC 0017).
fn own_keys(k: &runtime::connectors::Connection) -> Result<(), Error> {
    match &k.keys_from {
        Some(from) => Err(Error::Invalid(format!(
            "{} uses the keys of {from}: set or remove them on {from}",
            k.name
        ))),
        None => Ok(()),
    }
}

/// The broker's refusal, as the request's.
fn broker_error(why: String) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "broker", why)
}

/// Records a change to a key, without its value.
async fn record_secret(
    api: &Api,
    person: &Person,
    action: &str,
    connection: &runtime::connectors::Connection,
    secret: &str,
    data: Value,
) -> Result<(), Error> {
    let mut conn = api.pool.get().await?;
    let tx = conn.transaction().await?;
    let mut data = data;
    data["connector"] = json!(connection.connector);
    data["connection"] = json!(connection.name);
    audit::append(
        &tx,
        &person.project_id,
        audit::Entry {
            actor: person.actor(),
            action: action.into(),
            target_kind: "secret".into(),
            target_id: secret.into(),
            data: audit::data(&data),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewSecret {
    value: String,
}

/// Whether a connector signs in with OAuth 2 rather than a key given.
fn signs_in(connector: &str) -> bool {
    agent_armory::catalog::find(connector).is_some_and(|e| {
        matches!(
            e.provider.sign_in,
            agent_armory::manifest::SignIn::OAuth2(_)
        )
    })
}

// MCP servers as connections (RFC 0013 step 4): a person adds one by its
// address and signs in on its own page; its tools are listed, each off
// until a person adds it to the catalog as a connector's action is. The
// broker keeps the sign-in and the server's client registration.

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewMcpServer {
    name: String,
    /// The server's address; taken from the plugin's server when
    /// `from_plugin` names one.
    #[serde(default)]
    url: String,
    /// The plugin's waiting server it is added from (RFC 0053).
    #[serde(default)]
    from_plugin: Option<FromPlugin>,
    title: String,
    #[serde(default)]
    category: String,
    /// The name the server's sign-in page shows the application by.
    client_name: String,
    /// How it is signed in to (RFC 0071): `oauth`, MCP's own, unless
    /// given; `header` for keys in headers. A plugin's server whose
    /// headers carry secrets is `header` unless given.
    #[serde(default)]
    sign_in: Option<String>,
    /// For `header`, each header's name and its value, a key: the values
    /// go to the broker and are never answered.
    #[serde(default)]
    headers: std::collections::BTreeMap<String, String>,
}

/// A plugin's waiting MCP server, which a person adds (RFC 0053).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FromPlugin {
    plugin: String,
    server: String,
}

/// The waiting server `from` names, checked to be of `transport`.
async fn plugin_server(
    api: &Api,
    project_id: &str,
    from: &FromPlugin,
    transport: &str,
) -> Result<runtime::plugins::WaitingServer, ApiError> {
    let conn = api.pool.get().await.map_err(Error::from)?;
    let w = runtime::plugins::waiting(&**conn, project_id, &from.plugin, &from.server).await?;
    if w.transport != transport {
        let route = if w.transport == "http" {
            "/v1/mcp-servers"
        } else {
            "/v1/mcp-programs"
        };
        return Err(Error::Invalid(format!(
            "the server {} of the plugin {} is added at {route}",
            from.server, from.plugin
        ))
        .into());
    }
    Ok(w)
}

/// A program on this machine to add as an MCP server (RFC 0018).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewMcpProgram {
    name: String,
    title: String,
    #[serde(default)]
    category: String,
    /// The command and its arguments; taken from the plugin's server when
    /// `from_plugin` names one.
    #[serde(default)]
    command: Vec<String>,
    /// The plugin's waiting server it is added from (RFC 0053).
    #[serde(default)]
    from_plugin: Option<FromPlugin>,
    /// Its environment, by name, with values that may be keys: they go to
    /// the broker and are never answered.
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    read: Vec<String>,
    #[serde(default)]
    change: Vec<String>,
    #[serde(default)]
    network: bool,
}

/// Adds a program on this machine as an MCP server, a passkey's person's
/// alone: its environment's values go to the broker, it is started once
/// in its sandbox to list its tools, each off until a person switches it
/// on. A program whose tools cannot be listed stays, with why.
async fn add_mcp_program(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<NewMcpProgram>,
) -> Answer {
    let person = caller
        .passkey_person("add a program as an MCP server")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "add a program as an MCP server")?;
    caller.fresh("add a program as an MCP server")?;
    let project = person.project_id.clone();
    let mut command = req.command;
    if let Some(from) = &req.from_plugin {
        let w = plugin_server(&api, &project, from, "stdio").await?;
        if command.is_empty() {
            command = w.command.clone();
        } else if command != w.command {
            return Err(Error::Invalid(format!(
                "the plugin's server runs {:?}",
                w.command.join(" ")
            ))
            .into());
        }
    }
    let program = runtime::mcp::Program {
        command,
        env: req.env.keys().cloned().collect(),
        read: req.read,
        change: req.change,
        network: req.network,
    };
    let added = {
        let mut conn = api.pool.get().await.map_err(Error::from)?;
        let tx = conn.transaction().await.map_err(Error::from)?;
        let added = runtime::mcp::add_program(
            &tx,
            &person.actor(),
            &project,
            &req.name,
            &req.title,
            &req.category,
            &program,
        )
        .await?;
        if let Some(from) = &req.from_plugin {
            runtime::plugins::mark_added(
                &tx,
                &person.actor(),
                &project,
                &from.plugin,
                &from.server,
                &added.name,
            )
            .await?;
        }
        tx.commit().await.map_err(Error::from)?;
        added
    };
    let mut marker = [0u8; 32];
    getrandom::fill(&mut marker).map_err(|e| Error::Invalid(format!("no randomness: {e}")))?;
    let marker: String = marker.iter().map(|b| format!("{b:02x}")).collect();
    let secret = |s: &str| runtime::mcp::secret_name(&project, &added.name, s);
    let mut keys = vec![(secret(runtime::mcp::PROGRAM), marker)];
    for (name, value) in req.env {
        keys.push((secret(&runtime::mcp::Program::secret(&name)), value));
    }
    for (name, value) in keys {
        api.broker
            .put(&name, &agent_coffer::Secret::new(value))
            .await
            .map_err(broker_error)?;
    }
    let listed = api
        .broker
        .mcp_tools(&runtime::broker::McpServer {
            project_id: project.clone(),
            server: added.name.clone(),
            url: added.url.clone(),
        })
        .await;
    let (tools, why) = match listed {
        Ok(tools) => {
            let mut conn = api.pool.get().await.map_err(Error::from)?;
            let tx = conn.transaction().await.map_err(Error::from)?;
            runtime::mcp::listed(&tx, &person.actor(), &project, &added.name, &tools).await?;
            tx.commit().await.map_err(Error::from)?;
            (tools.len(), None)
        }
        Err(why) => (0, Some(why)),
    };
    Ok((
        StatusCode::CREATED,
        Json(
            json!({ "name": added.name, "title": added.title, "program": program,
                     "tools": tools, "tools_error": why }),
        ),
    )
        .into_response())
}

/// The project's MCP servers, each with whether it is signed in to and
/// the tools it last listed, each saying whether it is on.
async fn list_mcp_servers(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("connectors:read")?;
    let names = api
        .broker
        .status()
        .await
        .map(|s| s.names)
        .unwrap_or_default();
    let conn = api.pool.get().await.map_err(Error::from)?;
    let on: Vec<String> = runtime::agents::tools(&**conn, caller.project_id())
        .await?
        .into_iter()
        .map(|t| t.name)
        .collect();
    let mut out = Vec::new();
    let lapsed = runtime::upkeep::lapsed(&**conn, caller.project_id()).await?;
    for s in runtime::mcp::servers(&**conn, caller.project_id()).await? {
        let tools: Vec<Value> = runtime::mcp::tools(&**conn, caller.project_id(), &s.name)
            .await?
            .into_iter()
            .map(|t| {
                let is_on = on.contains(&t.name);
                json!({ "name": t.name, "tool": t.tool, "title": t.title,
                        "description": t.description, "level": t.level, "on": is_on })
            })
            .collect();
        // A program has no sign-in: its key stands for one. A server with
        // keys in headers is signed in to once each has its value.
        let program = runtime::mcp::program(&**conn, caller.project_id(), &s.name).await?;
        let keys = if program.is_some() {
            vec![runtime::mcp::PROGRAM.to_string()]
        } else {
            s.secrets()
        };
        let signed_in = keys
            .iter()
            .all(|k| names.contains(&runtime::mcp::secret_name(caller.project_id(), &s.name, k)));
        out.push(
            json!({ "name": s.name, "url": s.url, "title": s.title, "category": s.category,
                         "client_name": s.client_name, "sign_in": s.sign_in, "headers": s.headers,
                         "signed_in": signed_in, "tools": tools,
                         "sign_in_lapsed": lapsed_of(&lapsed, &s.name), "program": program }),
        );
    }
    Ok(Json(json!({ "servers": out })).into_response())
}

/// A connection's lapsed sign-in, if it has one: why and since when
/// (RFC 0016).
fn lapsed_of(lapsed: &[runtime::upkeep::Lapsed], connection: &str) -> Value {
    lapsed.iter().find(|l| l.connection == connection).map_or(
        Value::Null,
        |l| json!({ "why": l.why, "since": runtime::gojson::time(&l.since) }),
    )
}

/// A connection's limits on calls (RFC 0016): a run's and a day's.
async fn connection_limits(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    caller.needs("connectors:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    known_connection(&**conn, caller.project_id(), &name).await?;
    let limits = runtime::upkeep::limits(&**conn, caller.project_id(), &name).await?;
    Ok(Json(limits).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewLimits {
    per_run: i32,
    per_day: i32,
}

/// A person sets a connection's limits: they keep a looping run from
/// hammering a service, so loosening them is a person's alone.
async fn set_connection_limits(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(l): Json<NewLimits>,
) -> Answer {
    let person = caller
        .passkey_person("set a connection's limits")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "set a connection's limits")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    known_connection(&**conn, &person.project_id, &name).await?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let limits = runtime::upkeep::set_limits(
        &tx,
        &person.actor(),
        &person.project_id,
        &name,
        l.per_run,
        l.per_day,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(limits).into_response())
}

/// Whether `name` is one of the project's connections or MCP servers.
async fn known_connection<C: tokio_postgres::GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<(), Error> {
    if runtime::connectors::connection(c, project_id, name)
        .await
        .is_ok()
    {
        return Ok(());
    }
    let mcp = runtime::mcp::servers(c, project_id).await?;
    if mcp.iter().any(|s| s.name == name) {
        Ok(())
    } else {
        Err(Error::NotFound(format!("a connection {name}")))
    }
}

/// Adds an MCP server by its address: a passkey's person's alone.
async fn add_mcp_server(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<NewMcpServer>,
) -> Answer {
    let person = caller.passkey_person("add an MCP server").map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "add an MCP server")?;
    let mut url = req.url.trim().to_string();
    let mut sign_in = req.sign_in.clone();
    if let Some(from) = &req.from_plugin {
        let w = plugin_server(&api, &person.project_id, from, "http").await?;
        let theirs = w.url.clone().unwrap_or_default();
        if url.is_empty() {
            url = theirs;
        } else if url != theirs {
            return Err(Error::Invalid(format!("the plugin's server is at {theirs}")).into());
        }
        // Its headers that carry secrets are the ones a person gives.
        if !w.headers.is_empty() {
            let lower = |names: Vec<&String>| -> std::collections::BTreeSet<String> {
                names.into_iter().map(|n| n.to_ascii_lowercase()).collect()
            };
            if sign_in.is_none() {
                sign_in = Some(runtime::mcp::HEADER.into());
            }
            if sign_in.as_deref() == Some(runtime::mcp::HEADER)
                && lower(w.headers.iter().collect()) != lower(req.headers.keys().collect())
            {
                return Err(Error::Invalid(format!(
                    "the plugin's server takes its keys in {}: give a value for each",
                    w.headers.join(", ")
                ))
                .into());
            }
        }
    }
    let sign_in = sign_in.unwrap_or_else(|| runtime::mcp::OAUTH.into());
    if req.headers.values().any(|v| v.is_empty()) {
        return Err(Error::Invalid("each header needs its value".into()).into());
    }
    let server = runtime::mcp::Server {
        name: req.name,
        url,
        title: req.title.trim().to_string(),
        category: req.category,
        client_name: req.client_name.trim().to_string(),
        sign_in,
        headers: req.headers.keys().cloned().collect(),
    };
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let added = runtime::mcp::add(&tx, &person.actor(), &person.project_id, &server).await?;
    if let Some(from) = &req.from_plugin {
        runtime::plugins::mark_added(
            &tx,
            &person.actor(),
            &person.project_id,
            &from.plugin,
            &from.server,
            &added.name,
        )
        .await?;
    }
    tx.commit().await.map_err(Error::from)?;
    if added.sign_in != runtime::mcp::HEADER {
        return Ok((StatusCode::CREATED, Json(added)).into_response());
    }
    // Keys in headers: the values go to the broker, then its tools are
    // listed, each off until a person switches it on. A server whose
    // tools cannot be listed stays, with why.
    for (header, value) in req.headers {
        let stored = runtime::mcp::secret_name(
            &person.project_id,
            &added.name,
            &runtime::mcp::header_secret(&header),
        );
        api.broker
            .put(&stored, &agent_coffer::Secret::new(value))
            .await
            .map_err(broker_error)?;
    }
    let (tools, why) = list_mcp_tools(&api, person, &added).await?;
    let mut out = json!(added);
    out["tools"] = json!(tools);
    out["tools_error"] = json!(why);
    Ok((StatusCode::CREATED, Json(out)).into_response())
}

/// Lists a server's tools with the keys the broker holds, and keeps them:
/// how many, or why they could not be listed.
async fn list_mcp_tools(
    api: &Api,
    person: &people::Person,
    s: &runtime::mcp::Server,
) -> Result<(usize, Option<String>), ApiError> {
    let listed = api
        .broker
        .mcp_tools(&runtime::broker::McpServer {
            project_id: person.project_id.clone(),
            server: s.name.clone(),
            url: s.url.clone(),
        })
        .await;
    match listed {
        Ok(tools) => {
            let mut conn = api.pool.get().await.map_err(Error::from)?;
            let tx = conn.transaction().await.map_err(Error::from)?;
            runtime::mcp::listed(&tx, &person.actor(), &person.project_id, &s.name, &tools).await?;
            runtime::upkeep::clear(&tx, &person.project_id, &s.name).await?;
            tx.commit().await.map_err(Error::from)?;
            Ok((tools.len(), None))
        }
        Err(why) => Ok((0, Some(why))),
    }
}

/// Gives the value of an MCP server's header again (RFC 0071), a
/// passkey's person's alone: the broker keeps it, the audit chain records
/// the header's name, and the tools are listed again with it.
async fn put_mcp_secret(
    State(api): State<Api>,
    caller: Caller,
    Path((name, header)): Path<(String, String)>,
    Json(req): Json<NewSecret>,
) -> Answer {
    let person = caller
        .passkey_person("give an MCP server's key")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "give an MCP server's key")?;
    caller.fresh("give an MCP server's key")?;
    if req.value.is_empty() {
        return Err(Error::Invalid("the header needs its value".into()).into());
    }
    let (s, header) = {
        let mut conn = api.pool.get().await.map_err(Error::from)?;
        let tx = conn.transaction().await.map_err(Error::from)?;
        let header =
            runtime::mcp::secret_set(&tx, &person.actor(), &person.project_id, &name, &header)
                .await?;
        let s = runtime::mcp::server(&*tx, &person.project_id, &name).await?;
        tx.commit().await.map_err(Error::from)?;
        (s, header)
    };
    let stored = runtime::mcp::secret_name(
        &person.project_id,
        &s.name,
        &runtime::mcp::header_secret(&header),
    );
    api.broker
        .put(&stored, &agent_coffer::Secret::new(req.value))
        .await
        .map_err(broker_error)?;
    let (tools, why) = list_mcp_tools(&api, person, &s).await?;
    Ok(Json(json!({ "tools": tools, "tools_error": why })).into_response())
}

/// Removes an MCP server, its tools and its sign-in: a passkey's person's.
async fn remove_mcp_server(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    let person = caller
        .passkey_person("remove an MCP server")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "remove an MCP server")?;
    let s = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::mcp::server(&**conn, &person.project_id, &name).await?
    };
    api.broker
        .mcp_forget(&runtime::broker::McpServer {
            project_id: person.project_id.clone(),
            server: s.name.clone(),
            url: s.url.clone(),
        })
        .await
        .map_err(broker_error)?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::mcp::remove(&tx, &person.actor(), &person.project_id, &name).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Begins a person's sign-in to an MCP server, on its own page.
async fn sign_in_mcp_server(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    Path(name): Path<String>,
    body: Option<Json<SignInRequest>>,
) -> Answer {
    let person = caller
        .passkey_person("sign the project in to an MCP server")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "sign the project in to an MCP server")?;
    let req = body.map(|Json(b)| b).unwrap_or_default();
    if let Some(back) = &req.return_to
        && !on_this_machine(back)
    {
        return Err(Error::Invalid("return_to is an address on this machine".into()).into());
    }
    let s = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::mcp::server(&**conn, &person.project_id, &name).await?
    };
    if s.sign_in != runtime::mcp::OAUTH {
        return Err(Error::Invalid(format!(
            "{name} takes keys in headers: give one at PUT /v1/mcp-servers/{name}/secrets/HEADER"
        ))
        .into());
    }
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .ok_or(Error::Invalid("no Host header".into()))?;
    let started = api
        .broker
        .mcp_sign_in_start(&runtime::broker::McpSignInStart {
            project_id: person.project_id.clone(),
            server: s.name,
            url: s.url,
            client_name: s.client_name,
            redirect: format!("http://{host}/v1/oauth/callback"),
            return_to: req.return_to,
            actor: person.actor(),
        })
        .await
        .map_err(broker_error)?;
    Ok(Json(started).into_response())
}

/// Lists an MCP server's tools again: a tool whose description changed,
/// or that is gone, leaves the catalog until a person switches it on
/// again. A person's.
async fn refresh_mcp_tools(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    let person = caller.person("list an MCP server's tools again")?;
    caller.role(people::Role::Admin, "list an MCP server's tools again")?;
    let s = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::mcp::server(&**conn, &person.project_id, &name).await?
    };
    let tools = api
        .broker
        .mcp_tools(&runtime::broker::McpServer {
            project_id: person.project_id.clone(),
            server: s.name.clone(),
            url: s.url,
        })
        .await
        .map_err(broker_error)?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let off =
        runtime::mcp::listed(&tx, &person.actor(), &person.project_id, &s.name, &tools).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "tools": tools.len(), "switched_off": off })).into_response())
}

// Sign-in apps (RFC 0013): the app registered with each provider that
// people sign in to. The application built on this server gives its own,
// shipped with it; a project may set its own instead, which wins. Both are
// kept by the broker; no answer holds a secret.

/// Each provider people sign in to, its connectors, and which apps the
/// project has for it.
async fn list_sign_in_apps(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("connectors:read")?;
    let status = api.broker.status().await;
    let names = status.as_ref().map(|s| s.names.clone()).unwrap_or_default();
    let has = |provider: &str, source| {
        let name = runtime::connectors::sign_in_app_name(caller.project_id(), provider, source);
        names.contains(&name)
    };
    let apps: Vec<Value> = agent_armory::catalog::signing_in()
        .into_iter()
        .map(|p| {
            let connectors: Vec<&str> = agent_armory::catalog::all()
                .iter()
                .filter(|e| e.provider.name == p.name)
                .map(|e| e.manifest.connector.name.as_str())
                .collect();
            let own = has(&p.name, runtime::connectors::AppSource::Own);
            let application = has(&p.name, runtime::connectors::AppSource::Application);
            let using = runtime::connectors::AppSource::ALL
                .into_iter()
                .find(|s| has(&p.name, *s))
                .map(|s| s.as_str());
            json!({ "provider": p.name, "title": p.title, "connectors": connectors,
                    "own": own, "application": application, "using": using })
        })
        .collect();
    Ok(Json(json!({ "apps": apps, "store": store_state(&status) })).into_response())
}

/// The provider and source a sign-in app's path names, and who may change
/// it: the project's own app is a passkey's person's alone; the
/// application's is given with its key, or by a person.
fn sign_in_app_path<'a>(
    caller: &Caller,
    provider: &'a str,
    source: &str,
) -> Result<(&'a str, runtime::connectors::AppSource), ApiError> {
    if agent_armory::catalog::signing_in()
        .iter()
        .all(|p| p.name != provider)
    {
        return Err(
            Error::NotFound(format!("no provider {provider} that people sign in to")).into(),
        );
    }
    let source = runtime::connectors::AppSource::parse(source)
        .ok_or_else(|| Error::NotFound(format!("no sign-in app {source}: own or application")))?;
    match source {
        runtime::connectors::AppSource::Own => {
            caller.passkey_person("set the project's own sign-in app")?;
        }
        runtime::connectors::AppSource::Application => {
            caller.needs("connectors:write")?;
            caller.not_device("set the application's sign-in app")?;
        }
    }
    Ok((provider, source))
}

/// Records a change to a sign-in app, without its secret.
async fn record_sign_in_app(
    api: &Api,
    caller: &Caller,
    action: &str,
    provider: &str,
    source: runtime::connectors::AppSource,
) -> Result<(), Error> {
    let mut conn = api.pool.get().await?;
    let tx = conn.transaction().await?;
    audit::append(
        &tx,
        caller.project_id(),
        audit::Entry {
            actor: caller.actor(),
            action: action.into(),
            target_kind: "sign_in_app".into(),
            target_id: provider.into(),
            data: audit::data(&json!({ "source": source.as_str() })),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Sets a provider's sign-in app; recorded only when it changes, so an
/// application may give its own at every start.
async fn set_sign_in_app(
    State(api): State<Api>,
    caller: Caller,
    Path((provider, source)): Path<(String, String)>,
    Json(app): Json<runtime::broker::SignInApp>,
) -> Answer {
    let (provider, source) = sign_in_app_path(&caller, &provider, &source)?;
    let id = app.client_id.trim();
    if id.is_empty() || id.len() > 512 || id.chars().any(char::is_whitespace) {
        return Err(
            Error::Invalid("client_id is the registered app's id, without spaces".into()).into(),
        );
    }
    let app = runtime::broker::SignInApp {
        client_id: id.to_string(),
        client_secret: app
            .client_secret
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    };
    let value = serde_json::to_string(&app).map_err(|e| Error::Invalid(e.to_string()))?;
    let name = runtime::connectors::sign_in_app_name(caller.project_id(), provider, source);
    let changed = api
        .broker
        .replace(&name, &agent_coffer::Secret::new(value))
        .await
        .map_err(broker_error)?;
    if changed {
        record_sign_in_app(&api, &caller, "sign_in_app.set", provider, source).await?;
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Removes a provider's sign-in app. Connections signed in with it ask a
/// person to sign in again once their tokens need refreshing.
async fn remove_sign_in_app(
    State(api): State<Api>,
    caller: Caller,
    Path((provider, source)): Path<(String, String)>,
) -> Answer {
    let (provider, source) = sign_in_app_path(&caller, &provider, &source)?;
    let name = runtime::connectors::sign_in_app_name(caller.project_id(), provider, source);
    let names = api.broker.status().await.map_err(broker_error)?.names;
    if !names.contains(&name) {
        return Err(
            Error::NotFound(format!("no {} sign-in app for {provider}", source.as_str())).into(),
        );
    }
    api.broker.remove(&name).await.map_err(broker_error)?;
    record_sign_in_app(&api, &caller, "sign_in_app.removed", provider, source).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct SignInRequest {
    /// Where the person goes once signed in: an address on this machine.
    #[serde(default)]
    return_to: Option<String>,
    /// Choose a place as they sign in, such as a Drive folder they have
    /// (RFC 0016), where the connector has a way to.
    #[serde(default)]
    pick: bool,
}

/// An address on this machine, the only kind a sign-in returns to, so the
/// server never sends a person elsewhere.
fn on_this_machine(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
    })
}

/// Makes what a connection's connector makes once signed in, such as its
/// Drive folder, with the sign-in it uses and without signing in again
/// (RFC 0017): for a connection that takes another's keys, made after it
/// is added. What is made is kept with its settings. A person's alone.
async fn make_connection(
    State(api): State<Api>,
    caller: Caller,
    matched: MatchedPath,
    Path(name): Path<String>,
) -> Answer {
    let person = caller
        .passkey_person("make what a connection needs")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "make what a connection needs")?;
    let (k, c) = named_connection(&api, &person.project_id, &matched, &name).await?;
    if !signs_in(&c.name) {
        return Err(Error::Invalid(format!("{} takes a key, not a sign-in", k.name)).into());
    }
    let settings = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::connectors::settings_of(&**conn, &person.project_id, &k.name, &c).await?
    };
    let made = api
        .broker
        .make(&runtime::broker::Make {
            project_id: person.project_id.clone(),
            connection: k.name.clone(),
            settings: settings.clone(),
        })
        .await
        .map_err(broker_error)?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let all = if made.is_empty() {
        settings
    } else {
        let mut all = settings;
        all.extend(made.clone());
        runtime::connectors::set_settings(
            &tx,
            &person.actor(),
            &person.project_id,
            &k.name,
            &c,
            &all,
        )
        .await?
    };
    audit::append(
        &tx,
        &person.project_id,
        audit::Entry {
            actor: person.actor(),
            action: "connection.made".into(),
            target_kind: "connection".into(),
            target_id: k.name.clone(),
            data: audit::data(&json!({ "made": made, "keys_from": k.keys_from })),
        },
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "connection": k.name, "made": made, "settings": all })).into_response())
}

/// Begins a person's sign-in to a connection's service (RFC 0013): the
/// service's own page, to open in their browser. A person's alone.
async fn sign_in(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    matched: MatchedPath,
    Path(name): Path<String>,
    body: Option<Json<SignInRequest>>,
) -> Answer {
    let person = caller
        .passkey_person("sign the project in to a service")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "sign the project in to a service")?;
    let req = body.map(|Json(b)| b).unwrap_or_default();
    if let Some(back) = &req.return_to
        && !on_this_machine(back)
    {
        return Err(Error::Invalid("return_to is an address on this machine".into()).into());
    }
    let (k, c) = named_connection(&api, &person.project_id, &matched, &name).await?;
    if !signs_in(&c.name) {
        return Err(Error::Invalid(format!("{} takes a key, not a sign-in", k.name)).into());
    }
    let settings = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::connectors::settings_of(&**conn, &person.project_id, &k.name, &c).await?
    };
    // The service sends the person back to this server, as the browser
    // reaches it.
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .ok_or(Error::Invalid("no Host header".into()))?;
    let started = api
        .broker
        .sign_in_start(&runtime::broker::SignInStart {
            project_id: person.project_id.clone(),
            connection: k.name.clone(),
            connector: c.name.to_string(),
            settings,
            redirect: format!("http://{host}/v1/oauth/callback"),
            return_to: req.return_to,
            actor: person.actor(),
            pick: req.pick,
        })
        .await
        .map_err(broker_error)?;
    Ok(Json(started).into_response())
}

#[derive(Deserialize)]
struct Callback {
    #[serde(default)]
    state: String,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    error: Option<String>,
    /// Every other parameter, such as what a sign-in that picks chose.
    #[serde(flatten)]
    returned: std::collections::BTreeMap<String, String>,
}

/// The service's answer to a sign-in: the code for tokens, kept by the
/// broker, recorded as the connection's key set by the person who began
/// it; then back to where they began, or a page saying it is done.
async fn oauth_callback(State(api): State<Api>, Query(c): Query<Callback>) -> Response {
    let page = |title: &str, words: &str| {
        let html = format!(
            "<!doctype html><meta charset=utf-8><title>{title}</title>\
             <body style=\"font:16px system-ui;margin:3em\"><h1>{title}</h1><p>{words}</p></body>"
        );
        (
            [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
            html,
        )
            .into_response()
    };
    let Some(code) = c.code else {
        let why = c.error.unwrap_or_else(|| "no code came back".into());
        return page(
            "Not signed in",
            &format!("The service said: {}", escape(&why)),
        );
    };
    let done = match api
        .broker
        .sign_in_finish(&runtime::broker::SignInFinish {
            state: c.state,
            code,
            returned: c.returned,
        })
        .await
    {
        Ok(done) => done,
        Err(why) => return page("Not signed in", &escape(&why)),
    };
    let recorded = async {
        let mut conn = api.pool.get().await?;
        let tx = conn.transaction().await?;
        // An MCP server's tools, as it listed them once signed in: each
        // off until a person switches it on.
        if let Some(tools) = &done.mcp_tools {
            runtime::mcp::listed(&tx, &done.actor, &done.project_id, &done.connection, tools)
                .await?;
        }
        // What the sign-in made, such as the folder its actions are kept
        // to, kept with the connection's other settings.
        if !done.settings.is_empty() {
            let c = runtime::connectors::find_in(&*tx, &done.project_id, &done.connector).await?;
            let mut all =
                runtime::connectors::settings_of(&*tx, &done.project_id, &done.connection, &c)
                    .await?;
            all.extend(done.settings.clone());
            runtime::connectors::set_settings(
                &tx,
                &done.actor,
                &done.project_id,
                &done.connection,
                &c,
                &all,
            )
            .await?;
        }
        // Signed in again: a lapse and its notice end (RFC 0016).
        runtime::upkeep::clear(&tx, &done.project_id, &done.connection).await?;
        audit::append(
            &tx,
            &done.project_id,
            audit::Entry {
                actor: done.actor.clone(),
                action: "secret.set".into(),
                target_kind: "secret".into(),
                target_id: done.secret.clone(),
                data: audit::data(&json!({
                    "connection": done.connection, "signed_in": true,
                })),
            },
        )
        .await?;
        tx.commit().await?;
        Ok::<(), Error>(())
    };
    if let Err(e) = recorded.await {
        return page("Signed in, not recorded", &escape(&e.to_string()));
    }
    match done.return_to {
        Some(back) => {
            let sep = if back.contains('?') { '&' } else { '?' };
            axum::response::Redirect::to(&format!("{back}{sep}signed_in={}", done.connection))
                .into_response()
        }
        None => page("Signed in", "You can close this tab."),
    }
}

/// Text made safe to put in a page.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Gives the project a connection's key: a person's alone.
async fn put_connector_secret(
    State(api): State<Api>,
    caller: Caller,
    matched: MatchedPath,
    Path((name, secret)): Path<(String, String)>,
    Json(req): Json<NewSecret>,
) -> Answer {
    let person = caller
        .passkey_person("give the project a key")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "give the project a key")?;
    caller.fresh("give the project a key")?;
    let (k, c) = named_connection(&api, &person.project_id, &matched, &name).await?;
    own_keys(&k)?;
    let stored = connection_secret(&person.project_id, &k, &c, &secret)?;
    if signs_in(&c.name) && c.secrets.first().map(String::as_str) == Some(secret.as_str()) {
        return Err(Error::Invalid(format!(
            "{secret} comes from signing in: POST /v1/connections/{}/sign-in",
            k.name
        ))
        .into());
    }
    let value = agent_coffer::Secret::new(req.value);
    api.broker
        .put(&stored, &value)
        .await
        .map_err(broker_error)?;
    record_secret(&api, person, "secret.set", &k, &secret, json!({})).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn remove_connector_secret(
    State(api): State<Api>,
    caller: Caller,
    matched: MatchedPath,
    Path((name, secret)): Path<(String, String)>,
) -> Answer {
    let person = caller
        .passkey_person("remove the project's key")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "remove the project's key")?;
    let (k, c) = named_connection(&api, &person.project_id, &matched, &name).await?;
    own_keys(&k)?;
    let stored = connection_secret(&person.project_id, &k, &c, &secret)?;
    if signs_in(&c.name) && c.secrets.first().map(String::as_str) == Some(secret.as_str()) {
        // Signing out: the service forgets the tokens too.
        api.broker
            .sign_out(&person.project_id, &k.name, &c.name)
            .await
            .map_err(broker_error)?;
    } else {
        api.broker.remove(&stored).await.map_err(broker_error)?;
    }
    record_secret(&api, person, "secret.removed", &k, &secret, json!({})).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Tries the project's key against its service, once.
async fn check_connector_secret(
    State(api): State<Api>,
    caller: Caller,
    matched: MatchedPath,
    Path((name, secret)): Path<(String, String)>,
) -> Answer {
    let person = caller.person("check the project's key")?;
    let (k, c) = named_connection(&api, &person.project_id, &matched, &name).await?;
    connection_secret(&person.project_id, &k, &c, &secret)?;
    let settings = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::connectors::settings_of(&**conn, &person.project_id, &k.name, &c).await?
    };
    let checked = api
        .broker
        .check(&person.project_id, &k.name, &secret, &settings)
        .await
        .map_err(broker_error)?;
    record_secret(
        &api,
        person,
        "secret.checked",
        &k,
        &secret,
        json!({ "ok": checked.ok }),
    )
    .await?;
    Ok(Json(checked).into_response())
}

// Notices: what the project's people are told, on each person's own feed,
// read by the application, which shows them as it likes (RFC 0004).

#[derive(Deserialize)]
struct FeedQuery {
    /// The last message read; none answers only the cursor.
    after: Option<i64>,
    /// Seconds to wait for a message when there is none yet, up to 30.
    wait: Option<u64>,
}

/// A person's own feed: their session only.
async fn notice_feed(State(api): State<Api>, caller: Caller, Query(q): Query<FeedQuery>) -> Answer {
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

async fn notice_seen(State(api): State<Api>, caller: Caller, Path(id): Path<i64>) -> Answer {
    let person = caller.person("mark a person's notices seen")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let new = runtime::notices::mark_seen(&tx, person, id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "seen": true, "was_new": new })).into_response())
}

/// The application tells its people of something of its own (RFC 0007).
async fn send_notice(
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
struct AcknowledgeNotices {
    key: String,
}

async fn acknowledge_notices(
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
struct NoticesQuery {
    before: Option<i64>,
    limit: Option<i64>,
}

// Rooms (RFC 0021 step 2): a person and agents of the project talking.

fn rooms_store(api: &Api) -> Result<&agent_post::store::Store, ApiError> {
    api.post.as_ref().ok_or_else(|| {
        Error::Invalid("rooms are not open on this server: it was started without them".into())
            .into()
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpenRoom {
    title: String,
    agents: Vec<String>,
    /// One of `agents`, answering first (RFC 0032).
    #[serde(default)]
    lead: Option<String>,
}

async fn open_room(State(api): State<Api>, caller: Caller, Json(req): Json<OpenRoom>) -> Answer {
    let person = caller.person("open a room")?;
    caller.role(people::Role::Operator, "open a room")?;
    let room = runtime::rooms::open(
        rooms_store(&api)?,
        &api.pool,
        &person.actor(),
        &person.project_id,
        &person.id,
        &req.title,
        &req.agents,
        req.lead.as_deref(),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(room)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoomLead {
    lead: Option<String>,
}

/// Chooses a room's lead, or none (RFC 0032).
async fn set_room_lead(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<RoomLead>,
) -> Answer {
    let person = caller.person("choose a room's lead")?;
    caller.role(people::Role::Operator, "choose a room's lead")?;
    let room = runtime::rooms::set_lead(
        rooms_store(&api)?,
        &api.pool,
        &person.actor(),
        &person.project_id,
        &person.id,
        &id,
        req.lead.as_deref(),
    )
    .await?;
    Ok(Json(room).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoomAgent {
    agent: String,
}

/// Adds an agent to a room (RFC 0032).
async fn add_room_agent(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<RoomAgent>,
) -> Answer {
    let person = caller.person("add an agent to a room")?;
    caller.role(people::Role::Operator, "add an agent to a room")?;
    let room = runtime::rooms::add_agent(
        rooms_store(&api)?,
        &api.pool,
        &person.actor(),
        &person.project_id,
        &person.id,
        &id,
        &req.agent,
    )
    .await?;
    Ok(Json(room).into_response())
}

/// Takes an agent out of a room (RFC 0032).
async fn remove_room_agent(
    State(api): State<Api>,
    caller: Caller,
    Path((id, agent)): Path<(String, String)>,
) -> Answer {
    let person = caller.person("take an agent out of a room")?;
    caller.role(people::Role::Operator, "take an agent out of a room")?;
    let room = runtime::rooms::remove_agent(
        rooms_store(&api)?,
        &api.pool,
        &person.actor(),
        &person.project_id,
        &person.id,
        &id,
        &agent,
    )
    .await?;
    Ok(Json(room).into_response())
}

async fn list_rooms(State(api): State<Api>, caller: Caller) -> Answer {
    let person = caller.person("list a person's rooms")?;
    caller.role(people::Role::Operator, "list a person's rooms")?;
    let rooms = runtime::rooms::list(
        rooms_store(&api)?,
        &api.pool,
        &person.project_id,
        &person.id,
    )
    .await?;
    Ok(Json(json!({ "rooms": rooms })).into_response())
}

async fn get_room(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    let person = caller.person("read a room")?;
    caller.role(people::Role::Operator, "read a room")?;
    let room = runtime::rooms::get(
        rooms_store(&api)?,
        &api.pool,
        &person.project_id,
        &person.id,
        &id,
    )
    .await?;
    Ok(Json(room).into_response())
}

#[derive(Deserialize)]
struct PostsQuery {
    after: Option<String>,
    limit: Option<i64>,
}

async fn room_posts(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Query(q): Query<PostsQuery>,
) -> Answer {
    let person = caller.person("read a room")?;
    caller.role(people::Role::Operator, "read a room")?;
    let posts = runtime::rooms::posts(
        rooms_store(&api)?,
        &api.pool,
        &person.project_id,
        &person.id,
        &id,
        q.after,
        q.limit.unwrap_or(200),
    )
    .await?;
    Ok(Json(json!({ "posts": posts })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SayInRoom {
    text: String,
}

async fn say_in_room(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<SayInRoom>,
) -> Answer {
    let person = caller.person("say something in a room")?;
    caller.role(people::Role::Operator, "say something in a room")?;
    let post = runtime::rooms::say(
        rooms_store(&api)?,
        &api.pool,
        &person.actor(),
        &person.project_id,
        &person.id,
        &id,
        &req.text,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(post)).into_response())
}

// Briefs (RFC 0025): a request a team of agents carries to a proposal.

async fn open_brief(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<runtime::briefs::NewBrief>,
) -> Answer {
    // A person, or an application's key with `briefs:write` (RFC 0027).
    caller.needs("briefs:write")?;
    let brief =
        runtime::briefs::open(&api.pool, &caller.actor(), caller.project_id(), &req).await?;
    Ok((StatusCode::CREATED, Json(brief)).into_response())
}

async fn list_briefs(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("briefs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let briefs = runtime::briefs::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "briefs": briefs })).into_response())
}

async fn get_brief(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("briefs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let brief = runtime::briefs::get(&**conn, caller.project_id(), &id).await?;
    Ok(Json(brief).into_response())
}

#[derive(Deserialize)]
struct EntriesQuery {
    after: Option<i64>,
}

async fn brief_entries(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Query(q): Query<EntriesQuery>,
) -> Answer {
    caller.needs("briefs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let entries = runtime::briefs::entries(&**conn, caller.project_id(), &id, q.after).await?;
    Ok(Json(json!({ "entries": entries })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SayOnBrief {
    text: String,
}

async fn say_on_brief(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<SayOnBrief>,
) -> Answer {
    let person = caller.person("say something on a brief")?;
    caller.role(people::Role::Operator, "say something on a brief")?;
    let entry = runtime::briefs::say(
        &api.pool,
        &person.actor(),
        &person.project_id,
        &id,
        &req.text,
    )
    .await?;
    Ok((StatusCode::CREATED, Json(entry)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecideBrief {
    /// `approve` or `return`.
    decision: String,
    #[serde(default)]
    comment: String,
}

async fn decide_brief(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<DecideBrief>,
) -> Answer {
    let person = caller.person("decide a brief's proposal")?;
    caller.role(people::Role::Operator, "decide a brief's proposal")?;
    let approve = match req.decision.as_str() {
        "approve" => true,
        "return" => false,
        other => {
            return Err(
                Error::Invalid(format!("a decision is approve or return, not {other}")).into(),
            );
        }
    };
    let brief = runtime::briefs::decide(
        &api.pool,
        &person.actor(),
        &person.project_id,
        &id,
        approve,
        &req.comment,
    )
    .await?;
    Ok(Json(brief).into_response())
}

async fn stop_brief(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("briefs:write")?;
    let brief = runtime::briefs::stop(&api.pool, &caller.actor(), caller.project_id(), &id).await?;
    Ok(Json(brief).into_response())
}

/// A person's own notices, with how many are unseen.
async fn list_notices(
    State(api): State<Api>,
    caller: Caller,
    Query(q): Query<NoticesQuery>,
) -> Answer {
    let person = caller.person("read a person's notices")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = runtime::notices::list(&**conn, &person.id, q.before, q.limit).await?;
    Ok(Json(list).into_response())
}

async fn get_notice_settings(State(api): State<Api>, caller: Caller) -> Answer {
    let person = caller.person("read a person's notice settings")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let settings = runtime::notices::settings(&**conn, &person.id).await?;
    Ok(Json(settings).into_response())
}

async fn set_notice_settings(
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

// Wakes: an application asks for an agent to run because something
// happened. agent-shift merges an agent's wakes that arrive together into
// one shift, one at a time, each through the agent's pre-flight.

/// Wakes an agent, recorded as `agent.woken`. Answers whether the wake was
/// new: a key already used wakes nothing more.
async fn wake_agent(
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
struct WakesQuery {
    agent_id: Option<String>,
    limit: Option<i64>,
}

/// The project's latest shifts, newest first (RFC 0008).
async fn list_shifts(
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
async fn list_wakes(State(api): State<Api>, caller: Caller, Query(q): Query<WakesQuery>) -> Answer {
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

// Limits: how many of the project's runs at once under one of its keys
// (RFC 0036).

/// The project's limits, with how many runs hold a place in each.
async fn list_limits(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:read")?;
    let rt = shift_runtime(&api)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = runtime::limits::list(&**conn, rt, caller.project_id()).await?;
    Ok(Json(json!({ "limits": list })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SetLimit {
    max_concurrent: i32,
}

/// Sets one of the project's limits.
async fn set_limit(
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
async fn remove_limit(State(api): State<Api>, caller: Caller, Path(key): Path<String>) -> Answer {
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

// Escalations: stuck work, stepped through the project's policy to the
// agents and people who can move it (RFC 0004).

use runtime::escalations::{self, Limits, Policies, Stuck};

async fn list_escalations(
    State(api): State<Api>,
    caller: Caller,
    Query(f): Query<escalations::Filter>,
) -> Answer {
    caller.needs("escalations:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = escalations::list(&**conn, caller.project_id(), &f).await?;
    Ok(Json(json!({ "escalations": list })).into_response())
}

async fn get_escalation(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("escalations:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    Ok(Json(escalations::get(&**conn, caller.project_id(), &id).await?).into_response())
}

/// Raises one of the application's kinds. One already open for the same
/// kind and subject is answered as it is, `raised` false.
async fn raise_escalation(State(api): State<Api>, caller: Caller, Json(s): Json<Stuck>) -> Answer {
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
struct Why {
    why: String,
}

/// The application ends one: the work moved.
async fn end_escalation(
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
struct EscalationAnswer {
    answer: String,
}

/// A person answers one: what they did, or why it can stay.
async fn answer_escalation(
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
async fn escalation_seen(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    let person = caller.person("mark an escalation seen")?;
    caller.role(people::Role::Operator, "mark an escalation seen")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let why = format!("marked seen by {}", person.name);
    let e = escalations::end(&tx, &person.actor(), &person.project_id, &id, &why).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(e).into_response())
}

async fn get_escalation_policies(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("policy:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let (policies, _) = escalations::settings(&**conn, caller.project_id()).await?;
    Ok(Json(policies).into_response())
}

async fn set_escalation_policies(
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

async fn get_escalation_limits(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("policy:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let (_, limits) = escalations::settings(&**conn, caller.project_id()).await?;
    Ok(Json(limits).into_response())
}

async fn set_escalation_limits(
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

/// What a run was given from its agent's memory; not found when it was
/// given no pack.
async fn run_memory(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let run = runs::get(&**conn, caller.project_id(), &id).await?;
    match memory::given(&**conn, &api.pool, &run).await? {
        Some(given) => Ok(Json(given).into_response()),
        None => Err(Error::NotFound("a memory pack for this run".into()).into()),
    }
}

/// The commands a run's agent ran or tried, with what decided each (RFC
/// 0066). What they printed is a run's content: a viewer reads the
/// commands without it.
async fn run_commands(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("runs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let run = runs::get(&**conn, caller.project_id(), &id).await?;
    let mut commands = gateway::commands(&**conn, caller.project_id(), &run.id).await?;
    if !caller.reads_content() {
        for c in &mut commands {
            c.output = None;
        }
    }
    Ok(Json(json!({ "commands": commands })).into_response())
}

/// The prompt a run's session was started with, exactly as it was given.
async fn run_prompt(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    match runs::prompt(&**conn, caller.project_id(), &id).await? {
        Some(prompt) => Ok(Json(json!({ "prompt": prompt })).into_response()),
        None => Err(
            Error::NotFound("a prompt for this run: it has not started a session".into()).into(),
        ),
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MemorySettings {
    tokens: i32,
}

/// The project's warm sandboxes (RFC 0069), newest first.
async fn list_warm_sandboxes(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("runs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = runtime::warm::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "warm_sandboxes": list })).into_response())
}

/// Ends a warm sandbox, recorded as `sandbox.ended`; its sandbox goes
/// soon after. 204, or 409 while a run is going in it.
async fn end_warm_sandbox(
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
async fn get_warm_settings(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("runs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let settings = runtime::warm::settings(&**conn, caller.project_id()).await?;
    Ok(Json(settings).into_response())
}

/// Sets the project's limit, recorded as `warm_settings.set`; a lower one
/// ends the oldest warm sandboxes over it. `runs:stop`, since it can only
/// end them.
async fn set_warm_settings(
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
async fn get_wake_settings(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let settings = runtime::wake_settings::get(&**conn, caller.project_id()).await?;
    Ok(Json(settings).into_response())
}

async fn set_wake_settings(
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
struct ShiftHook {
    url: String,
}

/// Where the application is asked what a shift that prepares runs.
async fn get_shift_hook(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    match runtime::shift_hook::get(&**conn, caller.project_id()).await? {
        Some(url) => Ok(Json(json!({ "url": url })).into_response()),
        None => Err(Error::NotFound("shift hook".into()).into()),
    }
}

async fn set_shift_hook(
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

async fn remove_shift_hook(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("wakes:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::shift_hook::remove(&tx, &caller.actor(), caller.project_id()).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

fn shift_runtime(api: &Api) -> Result<&runtime::wakes::Runtime, ApiError> {
    api.wakes.as_ref().ok_or_else(|| {
        ApiError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "internal",
            "the server's wakes are not running",
        )
    })
}

/// A project's schedules (RFC 0006).
async fn list_schedules(State(api): State<Api>, caller: Caller) -> Answer {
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

async fn get_schedule(State(api): State<Api>, caller: Caller, Path(key): Path<String>) -> Answer {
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

async fn put_schedule(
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

async fn remove_schedule(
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
async fn list_timers(State(api): State<Api>, caller: Caller) -> Answer {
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

async fn get_timer(State(api): State<Api>, caller: Caller, Path(key): Path<String>) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut t = runtime::timers::get(&**conn, caller.project_id(), &key).await?;
    if !caller.reads_content() {
        t.wake.task.clear();
        t.wake.data = Value::Null;
    }
    Ok(Json(t).into_response())
}

async fn put_timer(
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

async fn remove_timer(State(api): State<Api>, caller: Caller, Path(key): Path<String>) -> Answer {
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

async fn list_waits(State(api): State<Api>, caller: Caller) -> Answer {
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

async fn get_wait(State(api): State<Api>, caller: Caller, Path(key): Path<String>) -> Answer {
    caller.needs("wakes:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut w = runtime::waits::get(&**conn, caller.project_id(), &key).await?;
    if !caller.reads_content() {
        hide_wait(&mut w);
    }
    Ok(Json(w).into_response())
}

async fn put_wait(
    State(api): State<Api>,
    caller: Caller,
    Path(key): Path<String>,
    Json(req): Json<runtime::waits::NewWait>,
) -> Answer {
    caller.needs("wakes:write")?;
    let w = runtime::waits::put(&api.pool, &caller.actor(), caller.project_id(), &key, req).await?;
    Ok(Json(w).into_response())
}

async fn remove_wait(State(api): State<Api>, caller: Caller, Path(key): Path<String>) -> Answer {
    caller.needs("wakes:write")?;
    runtime::waits::remove(&api.pool, &caller.actor(), caller.project_id(), &key).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// What a signal carries to the agent it wakes.
#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct SignalBody {
    #[serde(default)]
    data: Value,
}

/// Sends a signal (RFC 0038): the wait on its key wakes its agent, or the
/// signal is kept until a wait on the key begins.
async fn send_signal(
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

async fn get_memory_settings(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let tokens = memory::tokens(&**conn, caller.project_id()).await?;
    Ok(Json(MemorySettings { tokens }).into_response())
}

async fn set_memory_settings(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<MemorySettings>,
) -> Answer {
    caller.needs("memory:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let tokens = memory::set_tokens(&tx, &caller.actor(), caller.project_id(), req.tokens).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(MemorySettings { tokens }).into_response())
}

async fn list_agent_memory(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Query(listing): Query<memory::Listing>,
) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let records = memory::records(&**conn, &api.pool, caller.project_id(), &id, &listing).await?;
    Ok(Json(json!({ "records": records })).into_response())
}

/// An agent's memory taken out (RFC 0034 step 5): its core notes and its
/// notes as files.
async fn export_agent_memory(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("memory:read")?;
    {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::agents::get(&**conn, caller.project_id(), &id).await?;
    }
    let memory = runtime::notes::export(&api.pool, &api.broker, caller.project_id(), &id).await?;
    Ok(Json(memory).into_response())
}

/// Brings an agent's memory in, as a person's saves: never a key's, since
/// it changes what every later run is told.
async fn import_agent_memory(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(memory): Json<runtime::notes::MemoryExport>,
) -> Answer {
    let person = caller
        .passkey_person("bring an agent's memory in")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "bring an agent's memory in")?;
    {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::agents::get(&**conn, &person.project_id, &id).await?;
    }
    let saved = runtime::notes::import(
        &api.pool,
        &api.broker,
        &person.actor(),
        &person.project_id,
        &id,
        &memory,
    )
    .await?;
    Ok(Json(json!({ "notes": saved })).into_response())
}

/// The application writes a record into an agent's memory, labelled as it
/// says: created, or the record that already says the same.
async fn write_agent_memory(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Json(req): Json<memory::NewRecord>,
) -> Answer {
    caller.needs("memory:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let (record, created) =
        memory::write(&tx, &caller.actor(), caller.project_id(), &id, req).await?;
    tx.commit().await.map_err(Error::from)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(record)).into_response())
}

async fn get_agent_memory(
    State(api): State<Api>,
    caller: Caller,
    Path((id, record)): Path<(String, i64)>,
) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let detail =
        memory::record_detail(&**conn, &api.pool, caller.project_id(), &id, record).await?;
    Ok(Json(detail).into_response())
}

/// A person forgets one of an agent's records.
async fn forget_agent_memory(
    State(api): State<Api>,
    caller: Caller,
    Path((id, record)): Path<(String, i64)>,
) -> Answer {
    let person = caller
        .passkey_person("forget an agent's memory")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Operator, "forget an agent's memory")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    memory::forget_record(&tx, &person.actor(), &person.project_id, &id, record).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Relabel {
    trust: String,
}

/// A person marks one of an agent's records trusted or untrusted.
async fn relabel_agent_memory(
    State(api): State<Api>,
    caller: Caller,
    Path((id, record)): Path<(String, i64)>,
    Json(req): Json<Relabel>,
) -> Answer {
    let person = caller
        .passkey_person("relabel an agent's memory")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Operator, "relabel an agent's memory")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let r = memory::relabel(
        &tx,
        &person.actor(),
        &person.project_id,
        &id,
        record,
        &req.trust,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(r).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Promote {
    to: memory::ShareTo,
}

/// A person shares one of an agent's records with its group or the
/// project.
async fn promote_agent_memory(
    State(api): State<Api>,
    caller: Caller,
    Path((id, record)): Path<(String, i64)>,
    Json(req): Json<Promote>,
) -> Answer {
    let person = caller
        .passkey_person("share an agent's memory")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Operator, "share an agent's memory")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let (shared, created) = memory::promote(
        &tx,
        &person.actor(),
        &person.project_id,
        &id,
        record,
        req.to,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(shared)).into_response())
}

async fn list_shared_memory(
    State(api): State<Api>,
    caller: Caller,
    Query(listing): Query<memory::Listing>,
) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let records = memory::shared(&**conn, &api.pool, caller.project_id(), &listing).await?;
    Ok(Json(json!({ "records": records })).into_response())
}

/// A person forgets a shared record.
async fn forget_shared_memory(
    State(api): State<Api>,
    caller: Caller,
    Path(record): Path<i64>,
) -> Answer {
    let person = caller
        .passkey_person("forget shared memory")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Operator, "forget shared memory")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    memory::forget_shared(&tx, &person.actor(), &person.project_id, record).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Where the project's events are delivered; not found when nowhere.
async fn get_event_endpoint(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("events:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    match events::get(&**conn, caller.project_id()).await? {
        Some(e) => Ok(Json(e).into_response()),
        None => Err(Error::NotFound("event endpoint".into()).into()),
    }
}

async fn set_event_endpoint(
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

async fn remove_event_endpoint(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("events:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    events::remove(&tx, &caller.actor(), caller.project_id()).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
struct After {
    #[serde(default)]
    after: i64,
}

/// A run's session events after `after`: what its page follows live.
async fn run_events(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Query(q): Query<After>,
) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let run = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runs::get(&**conn, caller.project_id(), &id).await?
    };
    let page = runtime::sessions::events(&api.pool, &api.keys, &run, q.after.max(0)).await?;
    Ok(Json(page).into_response())
}

/// What a run's harness printed, as plain text.
#[derive(Deserialize)]
struct AgUiQuery {
    /// How many of the run's events the client has: the answer waits
    /// until there are more, or the run ends, or `wait` runs out.
    #[serde(default)]
    known: usize,
    /// Seconds to wait for a new event, up to 30.
    #[serde(default)]
    wait: Option<u64>,
}

/// A run as AG-UI events (RFC 0015): the list so far, each under a key
/// that never changes, and whether the run has ended. Asked with how many
/// the client has, it waits for more.
async fn run_ag_ui(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Query(q): Query<AgUiQuery>,
) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let until =
        std::time::Instant::now() + std::time::Duration::from_secs(q.wait.unwrap_or(0).min(30));
    loop {
        let run = {
            let conn = api.pool.get().await.map_err(Error::from)?;
            runs::get(&**conn, caller.project_id(), &id).await?
        };
        // The harness's text; a session that cannot be read yet has none.
        let output = runtime::sessions::output(&api.pool, &api.keys, &run)
            .await
            .unwrap_or_default();
        let events = {
            let conn = api.pool.get().await.map_err(Error::from)?;
            runtime::agui::events(&**conn, &run, &output).await?
        };
        let ended = run.status == "ended";
        if ended || events.len() > q.known || std::time::Instant::now() >= until {
            return Ok(Json(json!({ "events": events, "ended": ended })).into_response());
        }
        tokio::time::sleep(std::time::Duration::from_millis(700)).await;
    }
}

async fn run_output(State(api): State<Api>, caller: Caller, Path(id): Path<String>) -> Answer {
    caller.needs("runs:read")?;
    reads_run_content(&caller)?;
    let run = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runs::get(&**conn, caller.project_id(), &id).await?
    };
    let text = runtime::sessions::output(&api.pool, &api.keys, &run).await?;
    Ok((
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; charset=utf-8",
        )],
        text,
    )
        .into_response())
}

/// Replaces a tool of the catalog: its description, schema, address and
/// approval; its name and kind stay.
async fn remove_tool(State(api): State<Api>, caller: Caller, Path(name): Path<String>) -> Answer {
    caller.needs("agents:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    agents::remove_tool(&tx, &caller.actor(), caller.project_id(), &name).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

async fn replace_tool(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(tool): Json<Tool>,
) -> Answer {
    caller.needs("agents:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    destructive_by_a_person(
        &*tx,
        &caller,
        &Tool {
            name: name.clone(),
            ..tool.clone()
        },
    )
    .await?;
    let tool = agents::replace_tool(&tx, &caller.actor(), caller.project_id(), &name, tool).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(tool).into_response())
}
