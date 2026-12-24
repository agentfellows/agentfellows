//! Rooms where people and agents talk, and the briefs they carry to a
//! proposal.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::Error;
use runtime::people::{self};
use serde::Deserialize;
use serde_json::json;

use crate::{Answer, Api, ApiError, Caller};

// Rooms (RFC 0021 step 2): a person and agents of the project talking.

fn rooms_store(api: &Api) -> Result<&agent_post::store::Store, ApiError> {
    api.post.as_ref().ok_or_else(|| {
        Error::Invalid("rooms are not open on this server: it was started without them".into())
            .into()
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct OpenRoom {
    title: String,
    agents: Vec<String>,
    /// One of `agents`, answering first (RFC 0032).
    #[serde(default)]
    lead: Option<String>,
}

pub(crate) async fn open_room(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<OpenRoom>,
) -> Answer {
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
pub(crate) struct RoomLead {
    lead: Option<String>,
}

/// Chooses a room's lead, or none (RFC 0032).
pub(crate) async fn set_room_lead(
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
pub(crate) struct RoomAgent {
    agent: String,
}

/// Adds an agent to a room (RFC 0032).
pub(crate) async fn add_room_agent(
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
pub(crate) async fn remove_room_agent(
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

pub(crate) async fn list_rooms(State(api): State<Api>, caller: Caller) -> Answer {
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

pub(crate) async fn get_room(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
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
pub(crate) struct PostsQuery {
    after: Option<String>,
    limit: Option<i64>,
}

pub(crate) async fn room_posts(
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
pub(crate) struct SayInRoom {
    text: String,
}

pub(crate) async fn say_in_room(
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

pub(crate) async fn open_brief(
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

pub(crate) async fn list_briefs(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("briefs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let briefs = runtime::briefs::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "briefs": briefs })).into_response())
}

pub(crate) async fn get_brief(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("briefs:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let brief = runtime::briefs::get(&**conn, caller.project_id(), &id).await?;
    Ok(Json(brief).into_response())
}

#[derive(Deserialize)]
pub(crate) struct EntriesQuery {
    after: Option<i64>,
}

pub(crate) async fn brief_entries(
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
pub(crate) struct SayOnBrief {
    text: String,
}

pub(crate) async fn say_on_brief(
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
pub(crate) struct DecideBrief {
    /// `approve` or `return`.
    decision: String,
    #[serde(default)]
    comment: String,
}

pub(crate) async fn decide_brief(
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

pub(crate) async fn stop_brief(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("briefs:write")?;
    let brief = runtime::briefs::stop(&api.pool, &caller.actor(), caller.project_id(), &id).await?;
    Ok(Json(brief).into_response())
}
