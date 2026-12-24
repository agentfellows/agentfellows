//! Agents and what they are given: their revisions, the tool catalog,
//! provider profiles and compute tiers.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::IntoResponse;
use runtime::Error;
use runtime::agents::{self, Settings, Tool};
use runtime::profiles::{self, Profile};
use runtime::tiers::{self, Tier};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{Answer, Api, ApiError, Caller, Once};

// Agents' settings and what they are checked against: the tool catalog,
// provider profiles and tiers (RFC 0001, step 2).

pub(crate) async fn list_tools(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("agents:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let tools = agents::tools(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "tools": tools })).into_response())
}

pub(crate) async fn add_tool(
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

pub(crate) async fn list_profiles(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("agents:read")?;
    let list = profiles::Store::new(api.pool.clone())
        .list(caller.project_id())
        .await?;
    Ok(Json(json!({ "profiles": list })).into_response())
}

pub(crate) async fn create_profile(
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

pub(crate) async fn change_profile(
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

pub(crate) async fn list_tiers(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("agents:read")?;
    let list = tiers::Store::new(api.pool.clone())
        .list(caller.project_id())
        .await?;
    Ok(Json(json!({ "tiers": list })).into_response())
}

/// Sets what a tier runs on; a body of `null` clears it.
pub(crate) async fn set_tier(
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

pub(crate) async fn get_agent(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("agents:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let agent = agents::get(&**conn, caller.project_id(), &id).await?;
    Ok(Json(agent).into_response())
}

pub(crate) async fn revise_agent(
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

pub(crate) async fn agent_revisions(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("agents:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = agents::revisions(&**conn, caller.project_id(), &id).await?;
    Ok(Json(json!({ "revisions": list })).into_response())
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RestoreRequest {
    revision: i32,
}

pub(crate) async fn restore_agent(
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

/// Takes a tool out of the catalog. Agents given it keep its name, so
/// adding it again gives it back to them.
pub(crate) async fn remove_tool(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    caller.needs("agents:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    agents::remove_tool(&tx, &caller.actor(), caller.project_id(), &name).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Replaces a tool of the catalog: its description, schema, address and
/// approval; its name and kind stay.
pub(crate) async fn replace_tool(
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
