//! A project's settings: the guardrail policy, the other settings a
//! person changes with a passkey, and the webhook secret.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::audit::{self};
use runtime::people::{self};
use runtime::{Error, gateway};
use serde::Deserialize;
use serde_json::{Value, json};

use super::proposals::start_assertion;
use crate::{Answer, Api, ApiError, Caller, Purpose};

// The tool gateway's settings: the guardrail policy every call is checked
// against, and the secret webhook calls are signed with (RFC 0001, step 4).

pub(crate) async fn get_policy(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("policy:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    Ok(Json(gateway::policy(&**conn, caller.project_id()).await?).into_response())
}

/// The command rules a project's commands are decided by (RFC 0066): its
/// own, then agent-guard's defaults it did not replace.
pub(crate) async fn get_command_rules(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("policy:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let rules = gateway::command_rules(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "rules": rules })).into_response())
}

pub(crate) async fn set_policy(
    State(api): State<Api>,
    caller: Caller,
    Json(policy): Json<Value>,
) -> Answer {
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
pub(crate) async fn get_settings(State(api): State<Api>, caller: Caller) -> Answer {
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
pub(crate) struct DryRunQuery {
    #[serde(default)]
    dry_run: bool,
}

/// Says what a document would change, section by section, changing
/// nothing. Applying it is `/v1/settings/start` and `/finish`.
pub(crate) async fn check_settings(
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
pub(crate) struct StartSettings {
    document: Value,
    sections: Vec<String>,
}

/// Starts the passkey assertion that applies the chosen sections of a
/// document, signed over their digest: a person's passkey session only.
pub(crate) async fn start_settings(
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
pub(crate) struct FinishSettings {
    ceremony: String,
    credential: webauthn_rs::prelude::PublicKeyCredential,
    document: Value,
    sections: Vec<String>,
}

/// Checks the person's passkey over the same document and sections, and
/// applies them in one transaction, recorded as `settings.imported`.
pub(crate) async fn finish_settings(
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
pub(crate) async fn new_webhook_secret(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("keys:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let secret = gateway::new_webhook_secret(&tx, &caller.actor(), caller.project_id()).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::CREATED, Json(json!({ "secret": secret }))).into_response())
}
