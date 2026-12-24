//! Skills and plugins: the skills a project keeps and the plugin packs
//! that bring them, scanned, planned and applied.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::Error;
use serde::Deserialize;
use serde_json::json;

use crate::{Answer, Api, ApiError, Caller};

/// The most a request saving a skill may be (RFC 0052): 5 MB of files,
/// with room for base64.
pub(crate) const SKILL_REQUEST_BYTES: usize = 8 << 20;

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
pub(crate) struct SkillIn {
    files: Vec<SkillFileIn>,
    source: Option<String>,
    expect_version: Option<i32>,
}

#[derive(Deserialize)]
pub(crate) struct SkillQuery {
    version: Option<i32>,
}

pub(crate) async fn list_skills(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("agents:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let skills = runtime::skill_library::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "skills": skills })).into_response())
}

pub(crate) async fn get_skill(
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
pub(crate) struct SkillFileQuery {
    path: String,
    version: Option<i32>,
}

/// One file of a library skill as text (RFC 0054).
pub(crate) async fn skill_file(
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
pub(crate) async fn save_skill(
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

pub(crate) async fn remove_skill(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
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

pub(crate) async fn list_plugins(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("plugins:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let plugins = runtime::plugins::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "plugins": plugins })).into_response())
}

pub(crate) async fn get_plugin(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    caller.needs("plugins:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let plugin = runtime::plugins::get(&**conn, caller.project_id(), &name).await?;
    Ok(Json(plugin).into_response())
}

/// Scans an installed plugin's files again (RFC 0056): advice for a
/// person deciding whether to trust it, never a decision.
pub(crate) async fn scan_plugin(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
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
pub(crate) async fn plan_plugin(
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
pub(crate) struct ApplyIn {
    fingerprint: String,
}

/// Applies a plan when it is still the change shown: 409 `changed` with
/// the new plan when it is not, 410 when it was applied, replaced or
/// expired.
pub(crate) async fn apply_plugin(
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
