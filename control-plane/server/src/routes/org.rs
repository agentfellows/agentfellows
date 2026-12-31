//! The organisation's shape: grades, roles, groups and their members.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::IntoResponse;
use runtime::Error;
use runtime::org::{self, GradeInput, GroupInput, Place, RoleInput};
use runtime::people;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{Answer, Api, Caller, Once};

// The organisation: grades, roles, groups and members (RFC 0001, step 2).
// Each change runs in one transaction with the rules over the whole tree;
// a change that breaks one is refused with every problem it causes.

pub(crate) async fn list_grades(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("org:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let grades = org::grades(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "grades": grades })).into_response())
}

pub(crate) async fn create_grade(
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

pub(crate) async fn replace_grade(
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

pub(crate) async fn list_roles(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("org:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let roles = org::roles(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "roles": roles })).into_response())
}

pub(crate) async fn create_role(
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

pub(crate) async fn replace_role(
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

pub(crate) async fn list_groups(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("org:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let groups = org::groups(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "groups": groups })).into_response())
}

/// A group to create: its place, and the id the application chose, a
/// UUID, or none for a new one.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewGroup {
    #[serde(default)]
    id: Option<String>,
    name: String,
    #[serde(default)]
    parent_id: Option<String>,
    #[serde(default)]
    lead_id: Option<String>,
}

pub(crate) async fn create_group(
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

pub(crate) async fn replace_group(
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

pub(crate) async fn list_members(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("org:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let members = org::members(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "members": members })).into_response())
}

/// A new member: a person of the project, or an agent, and their place.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewMember {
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

pub(crate) async fn add_member(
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

pub(crate) async fn move_member(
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
pub(crate) struct NewStatus {
    /// `active`, `paused` or `retired`.
    status: String,
    #[serde(default)]
    reason: String,
}

/// Pauses, resumes or retires a member. Retiring stops its runs not yet
/// ended, in the same transaction.
pub(crate) async fn set_member_status(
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Deleting {
    /// The agent's name, so nobody deletes the wrong one.
    name: String,
}

/// Deletes a retired agent and its history for good (RFC 0076). Nothing
/// brings it back, so only an admin who signed in just now may, never a
/// key: a leaked key could otherwise erase what it did.
pub(crate) async fn delete_member(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
    Query(q): Query<Deleting>,
) -> Answer {
    const WHAT: &str = "delete an agent for good";
    let (person, _) = caller.passkey_person(WHAT)?;
    caller.needs("org:write")?;
    caller.role(people::Role::Admin, WHAT)?;
    caller.fresh(WHAT)?;
    runtime::erase::forever(
        &api.pool,
        &api.broker,
        api.post.as_ref(),
        &person.actor(),
        &person.project_id,
        &id,
        &q.name,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
