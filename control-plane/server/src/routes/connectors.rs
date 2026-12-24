//! Connectors and connections: the catalogue, a project's connections,
//! its own connectors, their secrets and the calls made through them.

use axum::Json;
use axum::extract::{MatchedPath, Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use runtime::Error;
use runtime::audit::{self};
use runtime::people::{self, Person};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Answer, Api, ApiError, Caller};

// Connectors: the outside services whose actions are tools (RFC 0002), set
// up in a project as named connections (RFC 0009). Their keys go from a
// person, through the server, to the broker, which keeps them; the server
// keeps no key and logs none. The `/v1/connectors/{name}/...` routes mean
// the connection named as the connector; `/v1/connections/{name}/...` any.

/// Whether the project has set each key a connection needs, by the store's
/// names; `None` when the broker could not be read.
fn secret_states(
    project_id: &str,
    connection: &str,
    c: &runtime::connectors::Connector,
    names: &Option<Vec<String>>,
) -> Vec<Value> {
    c.secrets
        .iter()
        .map(|s| {
            let name = runtime::connectors::stored_secret_name(project_id, connection, &c.name, s);
            let set = names.as_ref().map(|n| n.contains(&name));
            json!({ "name": s, "set": set })
        })
        .collect()
}

/// A connection's settings with the project's values.
async fn setting_states(
    conn: &deadpool_postgres::Object,
    project_id: &str,
    connection: &str,
    c: &runtime::connectors::Connector,
) -> Result<Vec<Value>, Error> {
    let values = runtime::connectors::settings_of(&***conn, project_id, connection, c).await?;
    Ok(c.settings
        .iter()
        .map(|s| {
            json!({ "name": s.name, "description": s.description, "required": s.required,
                    "default": s.default, "sends_key": s.sends_key, "value": values.get(&s.name) })
        })
        .collect())
}

/// The broker's store, as the lists tell it.
pub(crate) fn store_state(status: &Result<runtime::broker::StoreStatus, String>) -> Value {
    match status {
        Ok(s) => json!({ "status": s.status, "detail": s.detail, "describe": s.describe,
                         "writable": s.writable }),
        Err(why) => json!({ "status": "down", "detail": why }),
    }
}

/// Every connector, and whether the project has set each key it needs on
/// the connection named as it. When the broker cannot be reached, `set` is
/// null and `store` says why.
pub(crate) async fn list_connectors(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("connectors:read")?;
    let status = api.broker.status().await;
    let names = status.as_ref().map(|s| s.names.clone()).ok();
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut connectors: Vec<Value> = Vec::new();
    for c in runtime::connectors::all() {
        let secrets = secret_states(caller.project_id(), &c.name, &c, &names);
        let settings = setting_states(&conn, caller.project_id(), &c.name, &c).await?;
        connectors.push(json!({
            "name": c.name, "title": c.title, "category": c.category, "hosts": c.hosts, "actions": c.actions,
            "limits": c.limits, "secrets": secrets, "one_key": c.one_key, "settings": settings,
            "signs_in": signs_in(&c.name),
        }));
    }
    Ok(Json(json!({ "connectors": connectors, "store": store_state(&status) })).into_response())
}

/// The project's connections, each with its connector, the tools its
/// actions are, which keys are set and its settings.
pub(crate) async fn list_connections(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("connectors:read")?;
    let status = api.broker.status().await;
    let names = status.as_ref().map(|s| s.names.clone()).ok();
    let conn = api.pool.get().await.map_err(Error::from)?;
    let mut out: Vec<Value> = Vec::new();
    let lapsed = runtime::upkeep::lapsed(&**conn, caller.project_id()).await?;
    for k in runtime::connectors::connections(&**conn, caller.project_id()).await? {
        let c = runtime::connectors::find_in(&**conn, caller.project_id(), &k.connector).await?;
        let tools: Vec<String> = c
            .actions
            .iter()
            .map(|a| runtime::connectors::tool_name(&k.name, a))
            .collect();
        let application_actions =
            runtime::connectors::application_actions(&**conn, caller.project_id(), &k.name).await?;
        let actions: Vec<Value> = c
            .actions
            .iter()
            .map(|a| {
                json!({
                    "tool": runtime::connectors::tool_name(&k.name, a),
                    "about": a.about, "level": a.level, "ask_first": a.needs_approval, "outside": a.outside,
                    "public": a.public,
                })
            })
            .collect();
        out.push(json!({
            "name": k.name, "connector": c.name, "title": c.title, "category": c.category, "tools": tools,
            "actions": actions, "keys_from": k.keys_from, "signs_in": signs_in(&c.name),
            "secrets": secret_states(caller.project_id(), k.keys(), &c, &names),
            "settings": setting_states(&conn, caller.project_id(), &k.name, &c).await?,
            "application_actions": application_actions,
            "application_needs_approval": c
                .actions
                .iter()
                .filter(|a| a.needs_approval && application_actions.contains(&a.name.to_string()))
                .map(|a| a.name.clone())
                .collect::<Vec<_>>(),
            "sign_in_lapsed": lapsed_of(&lapsed, k.keys()),
        }));
    }
    Ok(Json(json!({ "connections": out, "store": store_state(&status) })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewConnection {
    connector: String,
    name: String,
    /// The connection whose keys it uses, of the same connector (RFC 0017).
    #[serde(default)]
    keys_from: Option<String>,
}

pub(crate) async fn list_project_connectors(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("connectors:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let all = runtime::project_connectors::list(&**conn, caller.project_id()).await?;
    Ok(Json(json!({ "connectors": all })).into_response())
}

#[derive(Deserialize)]
pub(crate) struct VersionQuery {
    version: Option<i32>,
}

pub(crate) async fn get_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Query(q): Query<VersionQuery>,
) -> Answer {
    caller.needs("connectors:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    let v = runtime::project_connectors::version(&**conn, caller.project_id(), &name, q.version)
        .await?;
    Ok(Json(v).into_response())
}

/// A project's own connector, its first version (RFC 0070): any member
/// who may change connectors drafts one; it waits for an admin.
pub(crate) async fn add_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Json(body): Json<runtime::project_connectors::Save>,
) -> Answer {
    caller.needs("connectors:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let v =
        runtime::project_connectors::save(&tx, &caller.actor(), caller.project_id(), None, &body)
            .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::CREATED, Json(v)).into_response())
}

/// The most bytes of a request to draft a connector: an API description
/// as JSON, which for a large service runs to megabytes.
pub(crate) const DRAFT_REQUEST_BYTES: usize = 16 << 20;

/// A connector drafted from the API description the request carries, as
/// `fella connectors draft` drafts one, and checked as a save is. Nothing
/// is kept, and no address is fetched.
pub(crate) async fn draft_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Json(body): Json<runtime::project_connectors::DraftFrom>,
) -> Answer {
    caller.needs("connectors:write")?;
    let drafted = runtime::project_connectors::draft(&body, api.directory.as_ref()).await?;
    Ok(Json(drafted).into_response())
}

/// A new version of a project's connector, which waits for an admin while
/// the version approved before stays in use.
pub(crate) async fn save_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(body): Json<runtime::project_connectors::Save>,
) -> Answer {
    caller.needs("connectors:write")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let v = runtime::project_connectors::save(
        &tx,
        &caller.actor(),
        caller.project_id(),
        Some(&name),
        &body,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(v).into_response())
}

#[derive(Deserialize)]
pub(crate) struct ApproveIn {
    version: i32,
    digest: String,
}

/// Approves a version of a project's connector: an admin's alone, with a
/// passkey's session from a recent sign-in, as approving says where the
/// connection's key may be sent, as a setting that sends the key does.
pub(crate) async fn approve_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(body): Json<ApproveIn>,
) -> Answer {
    let what = "approve a project's connector";
    let person = caller.passkey_person(what).map(|(p, _)| p)?;
    caller.role(people::Role::Admin, what)?;
    caller.fresh(what)?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let v = runtime::project_connectors::approve(
        &tx,
        &person.actor(),
        &person.project_id,
        &name,
        body.version,
        &body.digest,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(v).into_response())
}

/// Removes a project's connector, every version: an admin's alone.
pub(crate) async fn remove_project_connector(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    let what = "remove a project's connector";
    let person = caller.passkey_person(what).map(|(p, _)| p)?;
    caller.role(people::Role::Admin, what)?;
    // Its keys first, as for a connection: a connector that is gone must
    // leave none behind.
    let secrets = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::project_connectors::refuse_while_connected(&**conn, &person.project_id, &name)
            .await?;
        runtime::project_connectors::secrets(&**conn, &person.project_id, &name).await?
    };
    let names = api.broker.status().await.map_err(broker_error)?.names;
    for secret in &secrets {
        let stored = runtime::connectors::secret_name(&person.project_id, &name, secret);
        if names.contains(&stored) {
            api.broker.remove(&stored).await.map_err(broker_error)?;
        }
    }
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::project_connectors::remove(&tx, &person.actor(), &person.project_id, &name).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Sets up a connector again under a name of its own: a person's alone.
pub(crate) async fn add_connection(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<NewConnection>,
) -> Answer {
    let person = caller.passkey_person("add a connection").map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "add a connection")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let added = runtime::connectors::add_connection(
        &tx,
        &person.actor(),
        &person.project_id,
        &req.connector,
        &req.name,
        req.keys_from.as_deref(),
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok((StatusCode::CREATED, Json(added)).into_response())
}

/// Removes an added connection with its keys and its tools: a person's
/// alone. A connector's own connection stays.
pub(crate) async fn remove_connection(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    let person = caller
        .passkey_person("remove a connection")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "remove a connection")?;
    let (k, c) = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::connectors::connection(&**conn, &person.project_id, &name).await?
    };
    if k.name == c.name {
        return Err(Error::Invalid(format!(
            "{name} is the connector's own connection and stays; remove its keys instead"
        ))
        .into());
    }
    // The keys first: a connection that is gone must leave none behind.
    let names = api.broker.status().await.map_err(broker_error)?.names;
    // Keys it only used are another connection's, and stay (RFC 0017).
    let own = if k.keys_from.is_some() {
        &[][..]
    } else {
        &c.secrets[..]
    };
    for secret in own {
        // A model provider's key is the project's, shared with other
        // connectors: it stays.
        if runtime::connectors::key_connection(&name, &c.name, secret) != name {
            continue;
        }
        let stored = runtime::connectors::secret_name(&person.project_id, &name, secret);
        if names.contains(&stored) {
            api.broker.remove(&stored).await.map_err(broker_error)?;
            record_secret(&api, person, "secret.removed", &k, secret, json!({})).await?;
        }
    }
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::connectors::remove_connection(&tx, &person.actor(), &person.project_id, &name).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ApplicationActions {
    actions: Vec<String>,
}

/// Sets the actions of a connection that applications may call with their
/// API keys: a person's alone, so a key that leaks reaches only what a
/// person allowed.
pub(crate) async fn set_application_actions(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(req): Json<ApplicationActions>,
) -> Answer {
    let person = caller
        .passkey_person("allow applications to call a connection's actions")
        .map(|(p, _)| p)?;
    caller.role(
        people::Role::Admin,
        "allow applications to call a connection's actions",
    )?;
    let (k, c) = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::connectors::connection(&**conn, &person.project_id, &name).await?
    };
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let list = runtime::connectors::set_application_actions(
        &tx,
        &person.actor(),
        &person.project_id,
        &k.name,
        &c,
        &req.actions,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "actions": list })).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConnectorCall {
    action: String,
    #[serde(default)]
    input: Value,
    /// Check everything and do nothing (RFC 0027).
    #[serde(default)]
    dry_run: bool,
    /// Ask a person to approve the call, which is then done (RFC 0027).
    #[serde(default)]
    request_approval: bool,
}

/// An application's call of a connection's action, with its API key: only
/// an action a person allowed. The answer is the action's own. With
/// `dry_run` it is checked and not made; with `request_approval` it waits
/// for a person's approval, the only way to an action that needs approval.
pub(crate) async fn call_connection(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(req): Json<ConnectorCall>,
) -> Answer {
    caller.needs("connectors:call")?;
    let outcome = if req.dry_run {
        runtime::connectors::dry_run(
            &api.pool,
            &caller.actor(),
            caller.project_id(),
            &name,
            &req.action,
            req.input,
            req.request_approval,
        )
        .await
        .map(|answer| (StatusCode::OK, answer))
    } else if req.request_approval {
        runtime::connectors::propose(
            &api.pool,
            &caller.actor(),
            caller.project_id(),
            &name,
            &req.action,
            req.input,
        )
        .await
        // 202: accepted, and waiting for a person.
        .map(|made| (StatusCode::ACCEPTED, json!(made)))
    } else {
        runtime::connectors::call(
            &api.pool,
            &api.broker,
            &caller.actor(),
            caller.project_id(),
            &name,
            &req.action,
            req.input,
        )
        .await
        .map(|answer| (StatusCode::OK, answer))
    };
    match outcome {
        Ok((status, answer)) => Ok((status, Json(answer)).into_response()),
        Err(runtime::connectors::CallError::Refused(e)) => Err(e.into()),
        Err(runtime::connectors::CallError::OverLimit(why)) => {
            Err(ApiError::new(StatusCode::TOO_MANY_REQUESTS, "limit", why))
        }
        Err(runtime::connectors::CallError::Failed(why)) => Err(broker_error(why)),
    }
}

/// The connection `name` and its connector's manifest. Under
/// `/v1/connectors`, `name` must be a connector's own: the connection
/// named as it.
pub(crate) async fn named_connection(
    api: &Api,
    project_id: &str,
    matched: &MatchedPath,
    name: &str,
) -> Result<
    (
        runtime::connectors::Connection,
        runtime::connectors::Connector,
    ),
    Error,
> {
    if matched.as_str().starts_with("/v1/connectors/") {
        let c = {
            let conn = api.pool.get().await?;
            runtime::connectors::find_in(&**conn, project_id, name).await?
        };
        let k = runtime::connectors::Connection {
            name: name.into(),
            connector: c.name.clone(),
            keys_from: None,
        };
        return Ok((k, c));
    }
    let conn = api.pool.get().await?;
    runtime::connectors::connection(&**conn, project_id, name).await
}

/// Sets a connection's settings in the project: none is a secret.
pub(crate) async fn set_connector_settings(
    State(api): State<Api>,
    caller: Caller,
    matched: MatchedPath,
    Path(name): Path<String>,
    Json(settings): Json<serde_json::Map<String, Value>>,
) -> Answer {
    caller.needs("connectors:write")?;
    let (k, c) = named_connection(&api, caller.project_id(), &matched, &name).await?;
    // A setting that says where the key is sent, or keeps actions to a
    // place, is a person's to change. Settings are replaced as a whole, so
    // one sent as it is stays anyone's with the scope.
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let now = runtime::connectors::settings_of(&**conn, caller.project_id(), &k.name, &c).await?;
    if c.settings
        .iter()
        .filter(|s| s.sends_key || s.guards)
        .any(|s| {
            let value = |m: &serde_json::Map<String, Value>| {
                m.get(&s.name)
                    .and_then(Value::as_str)
                    .or(s.default.as_deref())
                    .map(String::from)
            };
            value(&settings) != value(&now)
        })
    {
        caller
            .passkey_person(
                "change where a connection's key is sent, or the place its actions are kept to",
            )
            .map(|(p, _)| p)?;
        caller.fresh("change where a key is sent")?;
    }
    let tx = conn.transaction().await.map_err(Error::from)?;
    let set = runtime::connectors::set_settings(
        &tx,
        &caller.actor(),
        caller.project_id(),
        &k.name,
        &c,
        &settings,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(set).into_response())
}

/// The store's name of `secret`, a key the connection needs.
fn connection_secret(
    project_id: &str,
    k: &runtime::connectors::Connection,
    c: &runtime::connectors::Connector,
    secret: &str,
) -> Result<String, Error> {
    if !c.secrets.iter().any(|s| s == secret) {
        return Err(Error::NotFound(format!("{} has no key {secret}", k.name)));
    }
    Ok(runtime::connectors::stored_secret_name(
        project_id,
        k.keys(),
        &c.name,
        secret,
    ))
}

/// Refuses to change a key a connection only uses: it is another
/// connection's, set or removed there (RFC 0017).
fn own_keys(k: &runtime::connectors::Connection) -> Result<(), Error> {
    match &k.keys_from {
        Some(from) => Err(Error::Invalid(format!(
            "{} uses the keys of {from}: set or remove them on {from}",
            k.name
        ))),
        None => Ok(()),
    }
}

/// The broker's refusal, as the request's.
pub(crate) fn broker_error(why: String) -> ApiError {
    ApiError::new(StatusCode::BAD_GATEWAY, "broker", why)
}

/// Records a change to a key, without its value.
async fn record_secret(
    api: &Api,
    person: &Person,
    action: &str,
    connection: &runtime::connectors::Connection,
    secret: &str,
    data: Value,
) -> Result<(), Error> {
    let mut conn = api.pool.get().await?;
    let tx = conn.transaction().await?;
    let mut data = data;
    data["connector"] = json!(connection.connector);
    data["connection"] = json!(connection.name);
    audit::append(
        &tx,
        &person.project_id,
        audit::Entry {
            actor: person.actor(),
            action: action.into(),
            target_kind: "secret".into(),
            target_id: secret.into(),
            data: audit::data(&data),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewSecret {
    pub(crate) value: String,
}

/// Whether a connector signs in with OAuth 2 rather than a key given.
pub(crate) fn signs_in(connector: &str) -> bool {
    agent_armory::catalog::find(connector).is_some_and(|e| {
        matches!(
            e.provider.sign_in,
            agent_armory::manifest::SignIn::OAuth2(_)
        )
    })
}

/// A connection's lapsed sign-in, if it has one: why and since when
/// (RFC 0016).
pub(crate) fn lapsed_of(lapsed: &[runtime::upkeep::Lapsed], connection: &str) -> Value {
    lapsed.iter().find(|l| l.connection == connection).map_or(
        Value::Null,
        |l| json!({ "why": l.why, "since": runtime::gojson::time(&l.since) }),
    )
}

/// A connection's limits on calls (RFC 0016): a run's and a day's.
pub(crate) async fn connection_limits(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    caller.needs("connectors:read")?;
    let conn = api.pool.get().await.map_err(Error::from)?;
    known_connection(&**conn, caller.project_id(), &name).await?;
    let limits = runtime::upkeep::limits(&**conn, caller.project_id(), &name).await?;
    Ok(Json(limits).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewLimits {
    per_run: i32,
    per_day: i32,
}

/// A person sets a connection's limits: they keep a looping run from
/// hammering a service, so loosening them is a person's alone.
pub(crate) async fn set_connection_limits(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(l): Json<NewLimits>,
) -> Answer {
    let person = caller
        .passkey_person("set a connection's limits")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "set a connection's limits")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    known_connection(&**conn, &person.project_id, &name).await?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let limits = runtime::upkeep::set_limits(
        &tx,
        &person.actor(),
        &person.project_id,
        &name,
        l.per_run,
        l.per_day,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(limits).into_response())
}

/// Whether `name` is one of the project's connections or MCP servers.
async fn known_connection<C: tokio_postgres::GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<(), Error> {
    if runtime::connectors::connection(c, project_id, name)
        .await
        .is_ok()
    {
        return Ok(());
    }
    let mcp = runtime::mcp::servers(c, project_id).await?;
    if mcp.iter().any(|s| s.name == name) {
        Ok(())
    } else {
        Err(Error::NotFound(format!("a connection {name}")))
    }
}

/// Gives the project a connection's key: a person's alone.
pub(crate) async fn put_connector_secret(
    State(api): State<Api>,
    caller: Caller,
    matched: MatchedPath,
    Path((name, secret)): Path<(String, String)>,
    Json(req): Json<NewSecret>,
) -> Answer {
    let person = caller
        .passkey_person("give the project a key")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "give the project a key")?;
    caller.fresh("give the project a key")?;
    let (k, c) = named_connection(&api, &person.project_id, &matched, &name).await?;
    own_keys(&k)?;
    let stored = connection_secret(&person.project_id, &k, &c, &secret)?;
    if signs_in(&c.name) && c.secrets.first().map(String::as_str) == Some(secret.as_str()) {
        return Err(Error::Invalid(format!(
            "{secret} comes from signing in: POST /v1/connections/{}/sign-in",
            k.name
        ))
        .into());
    }
    let value = agent_coffer::Secret::new(req.value);
    api.broker
        .put(&stored, &value)
        .await
        .map_err(broker_error)?;
    record_secret(&api, person, "secret.set", &k, &secret, json!({})).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub(crate) async fn remove_connector_secret(
    State(api): State<Api>,
    caller: Caller,
    matched: MatchedPath,
    Path((name, secret)): Path<(String, String)>,
) -> Answer {
    let person = caller
        .passkey_person("remove the project's key")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "remove the project's key")?;
    let (k, c) = named_connection(&api, &person.project_id, &matched, &name).await?;
    own_keys(&k)?;
    let stored = connection_secret(&person.project_id, &k, &c, &secret)?;
    if signs_in(&c.name) && c.secrets.first().map(String::as_str) == Some(secret.as_str()) {
        // Signing out: the service forgets the tokens too.
        api.broker
            .sign_out(&person.project_id, &k.name, &c.name)
            .await
            .map_err(broker_error)?;
    } else {
        api.broker.remove(&stored).await.map_err(broker_error)?;
    }
    record_secret(&api, person, "secret.removed", &k, &secret, json!({})).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Tries the project's key against its service, once.
pub(crate) async fn check_connector_secret(
    State(api): State<Api>,
    caller: Caller,
    matched: MatchedPath,
    Path((name, secret)): Path<(String, String)>,
) -> Answer {
    let person = caller.person("check the project's key")?;
    let (k, c) = named_connection(&api, &person.project_id, &matched, &name).await?;
    connection_secret(&person.project_id, &k, &c, &secret)?;
    let settings = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::connectors::settings_of(&**conn, &person.project_id, &k.name, &c).await?
    };
    let checked = api
        .broker
        .check(&person.project_id, &k.name, &secret, &settings)
        .await
        .map_err(broker_error)?;
    record_secret(
        &api,
        person,
        "secret.checked",
        &k,
        &secret,
        json!({ "ok": checked.ok }),
    )
    .await?;
    Ok(Json(checked).into_response())
}
