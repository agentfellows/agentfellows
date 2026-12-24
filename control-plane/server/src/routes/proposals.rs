//! Proposals: calls that wait for a person, and the passkey ceremonies
//! that decide them.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::agents::{self};
use runtime::people::{self, Person};
use runtime::{Error, proposals};
use serde::Deserialize;
use serde_json::json;

use super::people::passkeys_of;
use crate::{Answer, Api, ApiError, Caller, Purpose};

// Proposals: tool calls waiting for a person (RFC 0001, Proposals). Only a
// person's passkey decides one. A key may list them and relay a person's
// passkey from the application's own page; the decision is that person's.

#[derive(Deserialize)]
pub(crate) struct ProposalsQuery {
    status: Option<String>,
    limit: Option<i64>,
}

pub(crate) async fn list_proposals(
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

pub(crate) async fn get_proposal(
    State(api): State<Api>,
    caller: Caller,
    Path(id): Path<String>,
) -> Answer {
    caller.needs("approvals:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    Ok(Json(proposals::get(&**conn, caller.project_id(), &id).await?).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartDecision {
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
pub(crate) async fn start_decision(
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

/// The person a passkey assertion is asked of: a signed-in person is asked
/// only as themselves; a key names the person of its project.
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
pub(crate) async fn start_assertion<C: tokio_postgres::GenericClient>(
    api: &Api,
    c: &C,
    person: Person,
    purpose: Purpose,
) -> Answer {
    let passkeys = passkeys_of(c, &person.id).await?;
    let (ceremony, options) = api.passkeys.start_sign_in(person, passkeys, purpose)?;
    Ok(Json(json!({ "ceremony": ceremony, "options": options })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FinishDecision {
    ceremony: String,
    credential: webauthn_rs::prelude::PublicKeyCredential,
    decision: String,
}

/// Checks the person's passkey assertion and records their decision; an
/// approved proposal is then done. Answers the proposal as it then is.
pub(crate) async fn finish_decision(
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
    let answer = carry_out_if_approved(&api, caller.project_id(), approve, decided).await?;
    Ok(Json(answer).into_response())
}

/// What follows a decision, however it was made: an approved proposal is
/// carried out now, a declined one is answered as decided.
async fn carry_out_if_approved(
    api: &Api,
    project_id: &str,
    approve: bool,
    decided: proposals::Proposal,
) -> Result<proposals::Proposal, Error> {
    if approve {
        proposals::carry_out(&api.pool, &api.http, &api.broker, project_id, &decided.id).await
    } else {
        Ok(decided)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SessionDecision {
    /// `approve` or `decline`.
    decision: String,
}

/// Decides a proposal of a tool that decides with a session (RFC 0011),
/// as the signed-in person, a device's session included. A tool that
/// decides with a passkey is refused with `passkey`, so the application
/// can ask for the ceremony instead. An approved proposal is then done.
pub(crate) async fn decide_proposal(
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
    let answer = carry_out_if_approved(&api, caller.project_id(), approve, decided).await?;
    Ok(Json(answer).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DecideWithInput {
    /// `passkey` or `session`.
    decide_with: String,
}

/// Raises how a tool's proposals are decided to a passkey (RFC 0011): it
/// only asks more, so a person's session or a key may. Lowering it is
/// refused with `passkey`: it takes the ceremony.
pub(crate) async fn raise_decide_with(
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
pub(crate) async fn start_lowering(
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
pub(crate) struct FinishLowering {
    ceremony: String,
    credential: webauthn_rs::prelude::PublicKeyCredential,
    decide_with: String,
}

/// Checks the person's passkey assertion and sets how the tool's
/// proposals are decided, as `tool.decide_with_set` by that person.
pub(crate) async fn finish_lowering(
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
pub(crate) struct StartConfirm {
    /// Who confirms; a person's own session may leave it out.
    #[serde(default)]
    person_id: Option<String>,
    /// The words the person confirms, as the application shows them.
    what: String,
}

/// Starts a passkey assertion that confirms the application's own words
/// (RFC 0011), for a person's session or a key naming the person.
pub(crate) async fn start_confirm(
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
pub(crate) struct FinishConfirm {
    ceremony: String,
    credential: webauthn_rs::prelude::PublicKeyCredential,
    what: String,
}

/// Checks the person's passkey assertion over the same words and answers
/// what was confirmed, recorded as `person.confirmed`.
pub(crate) async fn finish_confirm(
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
