//! People and how they get in: invites, sign-in links, passkeys,
//! recovery codes and sessions.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::Error;
use runtime::people::{self};
use serde::Deserialize;
use serde_json::json;

use crate::{Answer, Api, ApiError, Caller, Purpose, Registering};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct InviteRequest {
    name: String,
    /// What they may do. Left out, a person invited by a key, the
    /// project's first, is an admin, and one invited by a person an
    /// operator.
    #[serde(default)]
    role: Option<people::Role>,
}

/// Adds a person and gives the code that lets them register a passkey,
/// shown once. Recorded as `person.invited`.
pub(crate) async fn invite_person(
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
pub(crate) struct SignInLinkRequest {
    /// Whether the person's passkeys, recovery codes and sessions stop
    /// working: for a lost device. Kept, for an address that moved.
    remove_old: bool,
}

/// A new sign-in link for someone already in the project, who stays the
/// same person (RFC 0061). An admin's, signed in with a passkey: a key
/// could otherwise make itself a way in as any person.
pub(crate) async fn make_sign_in_link(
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

pub(crate) async fn remove_person(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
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
pub(crate) struct RoleRequest {
    role: people::Role,
}

/// Gives a person another role (RFC 0061): an admin's, with a passkey's
/// session signed in for just now. Recorded as `person.role_changed`.
pub(crate) async fn set_person_role(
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
pub(crate) async fn get_me(caller: Caller) -> Answer {
    let person = caller.person("ask who they are")?;
    Ok(Json(json!({
        "person": person,
        "role": person.role,
        "scopes": person.role.scopes(),
    }))
    .into_response())
}

pub(crate) async fn list_people(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("people:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let people = people::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "people": people })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartRegistration {
    invite: String,
}

/// The invite is the proof: no key or session is needed.
pub(crate) async fn start_registration(
    State(api): State<Api>,
    Json(req): Json<StartRegistration>,
) -> Answer {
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
pub(crate) struct FinishRegistration {
    ceremony: String,
    credential: webauthn_rs::prelude::RegisterPublicKeyCredential,
    #[serde(default)]
    name: String,
}

/// Keeps the passkey, uses the invite up and signs the person in.
pub(crate) async fn finish_registration(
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
pub(crate) async fn list_passkeys(State(api): State<Api>, caller: Caller) -> Answer {
    let person = caller.person("list their passkeys")?.clone();
    let conn = api.pool.get().await.map_err(Error::from)?;
    let list = people::passkey_list(&**conn, &person.id).await?;
    let left = people::recovery_codes_left(&**conn, &person.id).await?;
    Ok(Json(json!({ "passkeys": list, "recovery_codes_left": left })).into_response())
}

/// Removes one of the caller's own passkeys, and ends the sessions it
/// opened; the last one is refused (RFC 0061).
pub(crate) async fn remove_passkey(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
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
pub(crate) async fn start_adding_passkey(State(api): State<Api>, caller: Caller) -> Answer {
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
pub(crate) async fn finish_adding_passkey(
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
pub(crate) async fn new_recovery_codes(State(api): State<Api>, caller: Caller) -> Answer {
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
pub(crate) struct Recover {
    code: String,
}

/// Signs a person in with a recovery code, which is then used up.
pub(crate) async fn recover(State(api): State<Api>, Json(req): Json<Recover>) -> Answer {
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let r = people::recover(&tx, &req.code).await?;
    tx.commit().await.map_err(Error::from)?;
    let body = json!({ "person": r.person, "session": r.session, "left": r.left });
    Ok(Json(body).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartSignIn {
    /// Empty: the browser offers the passkeys it holds for this site, and
    /// the answer says whose it is (RFC 0060).
    #[serde(default)]
    person_id: Option<String>,
}

/// A person's passkeys, each by its id, as webauthn-rs reads them.
pub(crate) async fn passkeys_of<C: tokio_postgres::GenericClient>(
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

pub(crate) async fn start_sign_in(State(api): State<Api>, Json(req): Json<StartSignIn>) -> Answer {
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
pub(crate) struct FinishSignIn {
    ceremony: String,
    credential: webauthn_rs::prelude::PublicKeyCredential,
}

pub(crate) async fn finish_sign_in(
    State(api): State<Api>,
    Json(req): Json<FinishSignIn>,
) -> Answer {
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
pub(crate) async fn sign_out(State(api): State<Api>, parts: axum::http::HeaderMap) -> Answer {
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
pub(crate) struct IssueSession {
    name: String,
}

/// Issues a session to one of the signed-in person's devices (RFC 0010),
/// by a passkey's session only. Its token is in this answer only.
pub(crate) async fn issue_session(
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
pub(crate) async fn list_sessions(State(api): State<Api>, caller: Caller) -> Answer {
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
pub(crate) async fn end_session(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    let person = caller.person("end a session")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    people::end_session(&tx, person, &id).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}
