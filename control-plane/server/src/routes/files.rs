//! A project's files: uploads, folders, text, versions, sharing and what
//! each agent may see.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use runtime::Error;
use runtime::people::{self};
use serde::Deserialize;
use serde_json::json;

use crate::{Answer, Api, Caller};

#[derive(Deserialize)]
pub(crate) struct UploadQuery {
    name: String,
}

/// Uploads a file for an agent's next run (RFC 0022), the bytes the body
/// and its type `Content-Type`: kept in the agent's own folder, under
/// `Added/`.
pub(crate) async fn upload_for_agent(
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
pub(crate) struct AddFileQuery {
    folder: String,
    name: String,
}

/// Adds a file to a folder of the project's files (RFC 0023), the bytes
/// the body; a taken name is numbered. A person's, or a key's with
/// `files:write`: adding a file gives no agent more than it may reach.
pub(crate) async fn upload_to_folder(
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
pub(crate) struct FileTextQuery {
    path: String,
    /// One of its earlier copies, by the time it was kept (RFC 0034).
    #[serde(default)]
    version: Option<String>,
}

/// A text file's words (RFC 0029). A person's, or a key's with
/// `files:read`, or `files:write`: a key that may add to the files may
/// read them.
pub(crate) async fn file_text(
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
pub(crate) struct FileVersionsQuery {
    path: String,
}

/// A text file's earlier copies, newest first (RFC 0034).
pub(crate) async fn file_versions(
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
pub(crate) struct RestoreFile {
    path: String,
    version: String,
}

/// Puts an earlier copy of a text file back, keeping what is there now as
/// a version (RFC 0034).
pub(crate) async fn restore_file(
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
pub(crate) struct MoveFile {
    from: String,
    to: String,
}

/// Moves a file with its earlier copies, as putting a note aside does
/// (RFC 0034); nothing is removed.
pub(crate) async fn move_file(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<MoveFile>,
) -> Answer {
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
pub(crate) struct SaveFileText {
    path: String,
    text: String,
}

/// Saves a Markdown file a person wrote or changed (RFC 0029), making it
/// when it is not there; what was there is kept as a version.
pub(crate) async fn save_file_text(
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

#[derive(Deserialize)]
pub(crate) struct FolderQuery {
    #[serde(default)]
    folder: String,
}

/// What a folder of the project's files holds (RFC 0023), the folder asked
/// what changed first, as an agent's use would. `note` says why the
/// folder could not be asked, when it could not.
pub(crate) async fn list_files(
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
pub(crate) struct FolderReq {
    folder: String,
}

/// Records a folder, so it is listed and shared before it holds a file.
pub(crate) async fn make_file_folder(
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
pub(crate) async fn file_sharing(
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
pub(crate) struct ShareReq {
    folder: String,
    member: runtime::files::Member,
    /// None takes the member's share away.
    role: Option<runtime::files::Role>,
}

/// Gives a member a role on a folder, or takes it away: a person's, with a
/// passkey, as what an agent may reach is the person's to say.
pub(crate) async fn share_files(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<ShareReq>,
) -> Answer {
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
pub(crate) struct RestrictReq {
    folder: String,
    restricted: bool,
}

/// Restricts a folder or opens it again: a person's, with a passkey.
pub(crate) async fn restrict_files(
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
pub(crate) async fn agent_files(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs_one_of(&["files:read", "files:write"])?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    runtime::agents::get(&**conn, caller.project_id(), &id).await?;
    let reach = runtime::files::reach(&**conn, caller.project_id(), &id).await?;
    Ok(Json(json!({ "folders": reach })).into_response())
}

/// The areas of the knowledge store an agent was given.
pub(crate) async fn agent_knowledge_areas(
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
pub(crate) struct KnowledgeAreasReq {
    areas: Vec<runtime::knowledge::Area>,
}

/// Gives an agent exactly these areas: a person's, with a passkey, as
/// what an agent may read and change is the person's to say.
pub(crate) async fn set_agent_knowledge_areas(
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
