//! `fella-server`: an agent system's runtime behind one HTTP API at `/v1`
//! (RFC 0001). `openapi.json` describes every route and is the source the
//! SDKs are made from; the README says what the server does.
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

use axum::extract::{FromRequestParts, Request, State};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use deadpool_postgres::{Manager, ManagerConfig, Pool, RecyclingMethod};
use runtime::audit::{self, Actor};
use runtime::idempotency::{self, Kept};
use runtime::keys::{self, Key};
use runtime::people::{self, Person};
use runtime::profiles::KeyLookup;
use runtime::{Error, connection_events, schema};
use serde::Serialize;
use serde_json::{Value, json};

use routes::agents::{
    add_tool, agent_revisions, change_profile, create_profile, get_agent, list_profiles,
    list_tiers, list_tools, remove_tool, replace_tool, restore_agent, revise_agent, set_tier,
};
use routes::budgets::{
    get_insights, list_budgets, list_limits, remove_budget, remove_limit, set_budget, set_limit,
};
use routes::connection_sign_in::{
    list_sign_in_apps, make_connection, oauth_callback, remove_sign_in_app, set_sign_in_app,
    sign_in,
};
use routes::connectors::{
    DRAFT_REQUEST_BYTES, add_connection, add_project_connector, approve_project_connector,
    call_connection, check_connector_secret, connection_limits, draft_project_connector,
    get_project_connector, list_connections, list_connectors, list_project_connectors,
    put_connector_secret, remove_connection, remove_connector_secret, remove_project_connector,
    save_project_connector, set_application_actions, set_connection_limits, set_connector_settings,
};
use routes::escalations::{
    answer_escalation, end_escalation, escalation_seen, get_escalation, get_escalation_limits,
    get_escalation_policies, list_escalations, raise_escalation, set_escalation_limits,
    set_escalation_policies,
};
use routes::events::{
    connection_events_page, get_event_endpoint, list_event_subscriptions, receive_hook,
    remove_event_endpoint, set_event_endpoint, subscribe_events, unsubscribe_events,
};
use routes::files::{
    agent_files, agent_knowledge_areas, file_sharing, file_text, file_versions, list_files,
    make_file_folder, move_file, restore_file, restrict_files, save_file_text,
    set_agent_knowledge_areas, share_files, upload_for_agent, upload_to_folder,
};
use routes::health::{health, health_parts, metrics, openapi};
use routes::mcp_servers::{
    add_mcp_program, add_mcp_server, list_mcp_servers, put_mcp_secret, refresh_mcp_tools,
    remove_mcp_server, set_mcp_fact_hosts, sign_in_mcp_server,
};
use routes::memory::{
    agent_core_notes, export_agent_memory, forget_agent_memory, forget_shared_memory,
    get_agent_memory, get_memory_settings, import_agent_memory, knowledge_store, list_agent_memory,
    list_shared_memory, project_notes, promote_agent_memory, rebuild_knowledge,
    relabel_agent_memory, set_agent_core_notes, set_knowledge_place, set_memory_settings,
    set_project_notes, write_agent_memory,
};
use routes::notices::{
    acknowledge_notices, get_notice_settings, list_notices, notice_feed, notice_seen, send_notice,
    set_notice_settings,
};
use routes::org::{
    add_member, create_grade, create_group, create_role, delete_member, list_grades, list_groups,
    list_members, list_roles, move_member, replace_grade, replace_group, replace_role,
    set_member_status,
};
use routes::people::{
    end_session, finish_adding_passkey, finish_registration, finish_sign_in, get_me, invite_person,
    issue_session, list_passkeys, list_people, list_sessions, make_sign_in_link,
    new_recovery_codes, recover, remove_passkey, remove_person, set_person_role, sign_out,
    start_adding_passkey, start_registration, start_sign_in,
};
use routes::project::{
    audit_areas, create_key, list_audit, list_keys, project, record_events, revoke_key, rotate_key,
    verify_audit,
};
use routes::proposals::{
    decide_proposal, finish_confirm, finish_decision, finish_lowering, get_proposal,
    list_proposals, raise_decide_with, start_confirm, start_decision, start_lowering,
};
use routes::rooms::{
    add_room_agent, brief_entries, decide_brief, get_brief, get_room, list_briefs, list_rooms,
    open_brief, open_room, remove_room_agent, room_posts, say_in_room, say_on_brief, set_room_lead,
    stop_brief,
};
use routes::runs::{
    answer_canvas, clear_hold, get_canvas_settings, get_run, import_memory, import_run, list_holds,
    list_questions, list_runs, request_run, run_ag_ui, run_canvas, run_canvases, run_commands,
    run_events, run_input, run_memory, run_output, run_prompt, run_skill, set_canvas_settings,
    set_hold, stop_run,
};
use routes::scheduling::{
    end_warm_sandbox, get_schedule, get_shift_hook, get_timer, get_wait, get_wake_settings,
    get_warm_settings, list_schedules, list_shifts, list_timers, list_waits, list_wakes,
    list_warm_sandboxes, put_schedule, put_timer, put_wait, remove_schedule, remove_shift_hook,
    remove_timer, remove_wait, send_signal, set_shift_hook, set_wake_settings, set_warm_settings,
    wake_agent,
};
use routes::settings::{
    check_settings, finish_settings, get_command_rules, get_policy, get_settings,
    new_webhook_secret, set_policy, start_settings,
};
use routes::skills::{
    SKILL_REQUEST_BYTES, apply_plugin, get_plugin, get_skill, list_plugins, list_skills,
    plan_plugin, remove_skill, save_skill, scan_plugin, skill_file,
};

// Each `mod name;` loads the module from `name.rs` (or `name/mod.rs`), a
// file of its own that this crate is made of.
pub mod broker;
mod console;
mod mcp;
pub mod passkeys;
mod place;
mod rate;
pub mod relay;
pub use passkeys::{Passkeys, Purpose, Registering};
mod routes;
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
        .route("/v1/mcp-servers/{name}/fact-hosts", put(set_mcp_fact_hosts))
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
        .route("/v1/members/{id}", put(move_member).delete(delete_member))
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
        .route("/v1/questions", get(list_questions))
        .route(
            "/v1/canvases/settings",
            get(get_canvas_settings).put(set_canvas_settings),
        )
        .route("/v1/runs/{id}/canvases", get(run_canvases))
        .route("/v1/runs/{id}/canvases/{n}", get(run_canvas))
        .route(
            "/v1/runs/{id}/canvases/{n}/answers/{block}",
            put(answer_canvas),
        )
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
    /// What a refusal also shows, such as the answer that came first.
    answer: Option<Value>,
}

impl ApiError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> ApiError {
        ApiError {
            status,
            code,
            message: message.into(),
            answer: None,
        }
    }

    /// A refusal that shows the answer already kept.
    fn with_answer(
        status: StatusCode,
        code: &'static str,
        message: impl Into<String>,
        answer: Value,
    ) -> ApiError {
        ApiError {
            answer: Some(answer),
            ..ApiError::new(status, code, message)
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
            Error::Gone(_) => (StatusCode::GONE, "gone"),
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
        let mut body = json!({ "error": { "code": self.code, "message": self.message } });
        if let Some(answer) = self.answer {
            body["error"]["answer"] = answer;
        }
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
