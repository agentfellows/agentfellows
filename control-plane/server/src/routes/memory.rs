//! Memory and knowledge: where it is kept, the notes agents carry, and
//! what an agent or the project remembers.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::people::{self};
use runtime::{Error, memory};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{Answer, Api, Caller};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct KnowledgePlaceReq {
    place: String,
}

/// The project's knowledge store (RFC 0020): its folder connection, how
/// many files and passages are indexed, and when the folder was last asked.
pub(crate) async fn knowledge_store(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let store = runtime::knowledge::store(&**conn, caller.project_id()).await?;
    Ok(Json(store).into_response())
}

/// Keeps the store in a folder connection: a person's, with a passkey.
pub(crate) async fn set_knowledge_place(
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
pub(crate) async fn rebuild_knowledge(State(api): State<Api>, caller: Caller) -> Answer {
    let person = caller.person("rebuild the knowledge index")?;
    caller.role(people::Role::Operator, "rebuild the knowledge index")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::knowledge::rebuild(&tx, &person.actor(), &person.project_id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// An agent's core notes (RFC 0014 step 3).
pub(crate) async fn agent_core_notes(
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
pub(crate) struct CoreNotesReq {
    text: String,
}

/// The project's notes, given to every run of every agent (RFC 0031).
pub(crate) async fn project_notes(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("project:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let notes = runtime::core_notes::project(&**conn, caller.project_id()).await?;
    Ok(Json(notes).into_response())
}

/// Replaces the project's notes: a person's alone, as every agent is told
/// them.
pub(crate) async fn set_project_notes(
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
pub(crate) async fn set_agent_core_notes(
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

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MemorySettings {
    tokens: i32,
}

pub(crate) async fn get_memory_settings(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("memory:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let tokens = memory::tokens(&**conn, caller.project_id()).await?;
    Ok(Json(MemorySettings { tokens }).into_response())
}

pub(crate) async fn set_memory_settings(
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

pub(crate) async fn list_agent_memory(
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
pub(crate) async fn export_agent_memory(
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
pub(crate) async fn import_agent_memory(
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
pub(crate) async fn write_agent_memory(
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

pub(crate) async fn get_agent_memory(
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
pub(crate) async fn forget_agent_memory(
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
pub(crate) struct Relabel {
    trust: String,
}

/// A person marks one of an agent's records trusted or untrusted.
pub(crate) async fn relabel_agent_memory(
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
pub(crate) struct Promote {
    to: memory::ShareTo,
}

/// A person shares one of an agent's records with its group or the
/// project.
pub(crate) async fn promote_agent_memory(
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

pub(crate) async fn list_shared_memory(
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
pub(crate) async fn forget_shared_memory(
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
