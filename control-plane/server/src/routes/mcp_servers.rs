//! MCP servers a project brings: adding, listing, their tools, secrets
//! and sign-in.

use axum::Json;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use runtime::Error;
use runtime::people::{self};
use serde::Deserialize;
use serde_json::{Value, json};

use super::connection_sign_in::{SignInRequest, on_this_machine};
use super::connectors::{NewSecret, broker_error, lapsed_of};
use crate::{Answer, Api, ApiError, Caller};

// MCP servers as connections (RFC 0013 step 4): a person adds one by its
// address and signs in on its own page; its tools are listed, each off
// until a person adds it to the catalog as a connector's action is. The
// broker keeps the sign-in and the server's client registration.

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewMcpServer {
    name: String,
    /// The server's address; taken from the plugin's server when
    /// `from_plugin` names one.
    #[serde(default)]
    url: String,
    /// The plugin's waiting server it is added from (RFC 0053).
    #[serde(default)]
    from_plugin: Option<FromPlugin>,
    title: String,
    #[serde(default)]
    category: String,
    /// The name the server's sign-in page shows the application by.
    client_name: String,
    /// How it is signed in to (RFC 0071): `oauth`, MCP's own, unless
    /// given; `header` for keys in headers. A plugin's server whose
    /// headers carry secrets is `header` unless given.
    #[serde(default)]
    sign_in: Option<String>,
    /// For `header`, each header's name and its value, a key: the values
    /// go to the broker and are never answered.
    #[serde(default)]
    headers: std::collections::BTreeMap<String, String>,
}

/// A plugin's waiting MCP server, which a person adds (RFC 0053).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FromPlugin {
    plugin: String,
    server: String,
}

/// The waiting server `from` names, checked to be of `transport`.
async fn plugin_server(
    api: &Api,
    project_id: &str,
    from: &FromPlugin,
    transport: &str,
) -> Result<runtime::plugins::WaitingServer, ApiError> {
    let conn = api.pool.get().await.map_err(Error::from)?;
    let w = runtime::plugins::waiting(&**conn, project_id, &from.plugin, &from.server).await?;
    if w.transport != transport {
        let route = if w.transport == "http" {
            "/v1/mcp-servers"
        } else {
            "/v1/mcp-programs"
        };
        return Err(Error::Invalid(format!(
            "the server {} of the plugin {} is added at {route}",
            from.server, from.plugin
        ))
        .into());
    }
    Ok(w)
}

/// A program on this machine to add as an MCP server (RFC 0018).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewMcpProgram {
    name: String,
    title: String,
    #[serde(default)]
    category: String,
    /// The command and its arguments; taken from the plugin's server when
    /// `from_plugin` names one.
    #[serde(default)]
    command: Vec<String>,
    /// The plugin's waiting server it is added from (RFC 0053).
    #[serde(default)]
    from_plugin: Option<FromPlugin>,
    /// Its environment, by name, with values that may be keys: they go to
    /// the broker and are never answered.
    #[serde(default)]
    env: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    read: Vec<String>,
    #[serde(default)]
    change: Vec<String>,
    #[serde(default)]
    network: bool,
}

/// Adds a program on this machine as an MCP server, a passkey's person's
/// alone: its environment's values go to the broker, it is started once
/// in its sandbox to list its tools, each off until a person switches it
/// on. A program whose tools cannot be listed stays, with why.
pub(crate) async fn add_mcp_program(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<NewMcpProgram>,
) -> Answer {
    let person = caller
        .passkey_person("add a program as an MCP server")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "add a program as an MCP server")?;
    caller.fresh("add a program as an MCP server")?;
    let project = person.project_id.clone();
    let mut command = req.command;
    if let Some(from) = &req.from_plugin {
        let w = plugin_server(&api, &project, from, "stdio").await?;
        if command.is_empty() {
            command = w.command.clone();
        } else if command != w.command {
            return Err(Error::Invalid(format!(
                "the plugin's server runs {:?}",
                w.command.join(" ")
            ))
            .into());
        }
    }
    let program = runtime::mcp::Program {
        command,
        env: req.env.keys().cloned().collect(),
        read: req.read,
        change: req.change,
        network: req.network,
    };
    let added = {
        let mut conn = api.pool.get().await.map_err(Error::from)?;
        let tx = conn.transaction().await.map_err(Error::from)?;
        let added = runtime::mcp::add_program(
            &tx,
            &person.actor(),
            &project,
            &req.name,
            &req.title,
            &req.category,
            &program,
        )
        .await?;
        if let Some(from) = &req.from_plugin {
            runtime::plugins::mark_added(
                &tx,
                &person.actor(),
                &project,
                &from.plugin,
                &from.server,
                &added.name,
            )
            .await?;
        }
        tx.commit().await.map_err(Error::from)?;
        added
    };
    let mut marker = [0u8; 32];
    getrandom::fill(&mut marker).map_err(|e| Error::Invalid(format!("no randomness: {e}")))?;
    let marker: String = marker.iter().map(|b| format!("{b:02x}")).collect();
    let secret = |s: &str| runtime::mcp::secret_name(&project, &added.name, s);
    let mut keys = vec![(secret(runtime::mcp::PROGRAM), marker)];
    for (name, value) in req.env {
        keys.push((secret(&runtime::mcp::Program::secret(&name)), value));
    }
    for (name, value) in keys {
        api.broker
            .put(&name, &agent_coffer::Secret::new(value))
            .await
            .map_err(broker_error)?;
    }
    let listed = api
        .broker
        .mcp_tools(&runtime::broker::McpServer {
            project_id: project.clone(),
            server: added.name.clone(),
            url: added.url.clone(),
        })
        .await;
    let (tools, why) = match listed {
        Ok(tools) => {
            let mut conn = api.pool.get().await.map_err(Error::from)?;
            let tx = conn.transaction().await.map_err(Error::from)?;
            runtime::mcp::listed(&tx, &person.actor(), &project, &added.name, &tools).await?;
            tx.commit().await.map_err(Error::from)?;
            (tools.len(), None)
        }
        Err(why) => (0, Some(why)),
    };
    Ok((
        StatusCode::CREATED,
        Json(
            json!({ "name": added.name, "title": added.title, "program": program,
                     "tools": tools, "tools_error": why }),
        ),
    )
        .into_response())
}

/// The project's MCP servers, each with whether it is signed in to and
/// the tools it last listed, each saying whether it is on.
pub(crate) async fn list_mcp_servers(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("connectors:read")?;
    let names = api
        .broker
        .status()
        .await
        .map(|s| s.names)
        .unwrap_or_default();
    let conn = api.pool.get().await.map_err(Error::from)?;
    let on: Vec<String> = runtime::agents::tools(&**conn, caller.project_id())
        .await?
        .into_iter()
        .map(|t| t.name)
        .collect();
    let mut out = Vec::new();
    let lapsed = runtime::upkeep::lapsed(&**conn, caller.project_id()).await?;
    for s in runtime::mcp::servers(&**conn, caller.project_id()).await? {
        let tools: Vec<Value> = runtime::mcp::tools(&**conn, caller.project_id(), &s.name)
            .await?
            .into_iter()
            .map(|t| {
                let is_on = on.contains(&t.name);
                json!({ "name": t.name, "tool": t.tool, "title": t.title,
                        "description": t.description, "level": t.level, "on": is_on })
            })
            .collect();
        // A program has no sign-in: its key stands for one. A server with
        // keys in headers is signed in to once each has its value.
        let program = runtime::mcp::program(&**conn, caller.project_id(), &s.name).await?;
        let keys = if program.is_some() {
            vec![runtime::mcp::PROGRAM.to_string()]
        } else {
            s.secrets()
        };
        let signed_in = keys
            .iter()
            .all(|k| names.contains(&runtime::mcp::secret_name(caller.project_id(), &s.name, k)));
        out.push(
            json!({ "name": s.name, "url": s.url, "title": s.title, "category": s.category,
                         "client_name": s.client_name, "sign_in": s.sign_in, "headers": s.headers,
                         "fact_hosts": s.fact_hosts,
                         "signed_in": signed_in, "tools": tools,
                         "sign_in_lapsed": lapsed_of(&lapsed, &s.name), "program": program }),
        );
    }
    Ok(Json(json!({ "servers": out })).into_response())
}

/// Adds an MCP server by its address: a passkey's person's alone.
pub(crate) async fn add_mcp_server(
    State(api): State<Api>,
    caller: Caller,
    Json(req): Json<NewMcpServer>,
) -> Answer {
    let person = caller.passkey_person("add an MCP server").map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "add an MCP server")?;
    let mut url = req.url.trim().to_string();
    let mut sign_in = req.sign_in.clone();
    if let Some(from) = &req.from_plugin {
        let w = plugin_server(&api, &person.project_id, from, "http").await?;
        let theirs = w.url.clone().unwrap_or_default();
        if url.is_empty() {
            url = theirs;
        } else if url != theirs {
            return Err(Error::Invalid(format!("the plugin's server is at {theirs}")).into());
        }
        // Its headers that carry secrets are the ones a person gives.
        if !w.headers.is_empty() {
            let lower = |names: Vec<&String>| -> std::collections::BTreeSet<String> {
                names.into_iter().map(|n| n.to_ascii_lowercase()).collect()
            };
            if sign_in.is_none() {
                sign_in = Some(runtime::mcp::HEADER.into());
            }
            if sign_in.as_deref() == Some(runtime::mcp::HEADER)
                && lower(w.headers.iter().collect()) != lower(req.headers.keys().collect())
            {
                return Err(Error::Invalid(format!(
                    "the plugin's server takes its keys in {}: give a value for each",
                    w.headers.join(", ")
                ))
                .into());
            }
        }
    }
    let sign_in = sign_in.unwrap_or_else(|| runtime::mcp::OAUTH.into());
    if req.headers.values().any(|v| v.is_empty()) {
        return Err(Error::Invalid("each header needs its value".into()).into());
    }
    let server = runtime::mcp::Server {
        name: req.name,
        url,
        title: req.title.trim().to_string(),
        category: req.category,
        client_name: req.client_name.trim().to_string(),
        sign_in,
        headers: req.headers.keys().cloned().collect(),
        // `add` starts it as the server's own host.
        fact_hosts: Vec::new(),
    };
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let added = runtime::mcp::add(&tx, &person.actor(), &person.project_id, &server).await?;
    if let Some(from) = &req.from_plugin {
        runtime::plugins::mark_added(
            &tx,
            &person.actor(),
            &person.project_id,
            &from.plugin,
            &from.server,
            &added.name,
        )
        .await?;
    }
    tx.commit().await.map_err(Error::from)?;
    if added.sign_in != runtime::mcp::HEADER {
        return Ok((StatusCode::CREATED, Json(added)).into_response());
    }
    // Keys in headers: the values go to the broker, then its tools are
    // listed, each off until a person switches it on. A server whose
    // tools cannot be listed stays, with why.
    for (header, value) in req.headers {
        let stored = runtime::mcp::secret_name(
            &person.project_id,
            &added.name,
            &runtime::mcp::header_secret(&header),
        );
        api.broker
            .put(&stored, &agent_coffer::Secret::new(value))
            .await
            .map_err(broker_error)?;
    }
    let (tools, why) = list_mcp_tools(&api, person, &added).await?;
    let mut out = json!(added);
    out["tools"] = json!(tools);
    out["tools_error"] = json!(why);
    Ok((StatusCode::CREATED, Json(out)).into_response())
}

/// Lists a server's tools with the keys the broker holds, and keeps them:
/// how many, or why they could not be listed.
async fn list_mcp_tools(
    api: &Api,
    person: &people::Person,
    s: &runtime::mcp::Server,
) -> Result<(usize, Option<String>), ApiError> {
    let listed = api
        .broker
        .mcp_tools(&runtime::broker::McpServer {
            project_id: person.project_id.clone(),
            server: s.name.clone(),
            url: s.url.clone(),
        })
        .await;
    match listed {
        Ok(tools) => {
            let mut conn = api.pool.get().await.map_err(Error::from)?;
            let tx = conn.transaction().await.map_err(Error::from)?;
            runtime::mcp::listed(&tx, &person.actor(), &person.project_id, &s.name, &tools).await?;
            runtime::upkeep::clear(&tx, &person.project_id, &s.name).await?;
            tx.commit().await.map_err(Error::from)?;
            Ok((tools.len(), None))
        }
        Err(why) => Ok((0, Some(why))),
    }
}

/// Gives the value of an MCP server's header again (RFC 0071), a
/// passkey's person's alone: the broker keeps it, the audit chain records
/// the header's name, and the tools are listed again with it.
pub(crate) async fn put_mcp_secret(
    State(api): State<Api>,
    caller: Caller,
    Path((name, header)): Path<(String, String)>,
    Json(req): Json<NewSecret>,
) -> Answer {
    let person = caller
        .passkey_person("give an MCP server's key")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "give an MCP server's key")?;
    caller.fresh("give an MCP server's key")?;
    if req.value.is_empty() {
        return Err(Error::Invalid("the header needs its value".into()).into());
    }
    let (s, header) = {
        let mut conn = api.pool.get().await.map_err(Error::from)?;
        let tx = conn.transaction().await.map_err(Error::from)?;
        let header =
            runtime::mcp::secret_set(&tx, &person.actor(), &person.project_id, &name, &header)
                .await?;
        let s = runtime::mcp::server(&*tx, &person.project_id, &name).await?;
        tx.commit().await.map_err(Error::from)?;
        (s, header)
    };
    let stored = runtime::mcp::secret_name(
        &person.project_id,
        &s.name,
        &runtime::mcp::header_secret(&header),
    );
    api.broker
        .put(&stored, &agent_coffer::Secret::new(req.value))
        .await
        .map_err(broker_error)?;
    let (tools, why) = list_mcp_tools(&api, person, &s).await?;
    Ok(Json(json!({ "tools": tools, "tools_error": why })).into_response())
}

/// The hosts to set as an MCP server's fact hosts.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewFactHosts {
    fact_hosts: Vec<String>,
}

/// Sets the hosts whose addresses an agent may be told after a person
/// approves a call of the server's tools (RFC 0073). It says where an
/// agent may be sent, as a setting that says where a key goes does, so it
/// is a passkey's admin's alone (RFC 0009), never an application's key.
pub(crate) async fn set_mcp_fact_hosts(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
    Json(req): Json<NewFactHosts>,
) -> Answer {
    let person = caller
        .passkey_person("set an MCP server's fact hosts")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "set an MCP server's fact hosts")?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let s = runtime::mcp::set_fact_hosts(
        &tx,
        &person.actor(),
        &person.project_id,
        &name,
        &req.fact_hosts,
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "fact_hosts": s.fact_hosts })).into_response())
}

/// Removes an MCP server, its tools and its sign-in: a passkey's person's.
pub(crate) async fn remove_mcp_server(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    let person = caller
        .passkey_person("remove an MCP server")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "remove an MCP server")?;
    let s = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::mcp::server(&**conn, &person.project_id, &name).await?
    };
    api.broker
        .mcp_forget(&runtime::broker::McpServer {
            project_id: person.project_id.clone(),
            server: s.name.clone(),
            url: s.url.clone(),
        })
        .await
        .map_err(broker_error)?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    runtime::mcp::remove(&tx, &person.actor(), &person.project_id, &name).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Begins a person's sign-in to an MCP server, on its own page.
pub(crate) async fn sign_in_mcp_server(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    Path(name): Path<String>,
    body: Option<Json<SignInRequest>>,
) -> Answer {
    let person = caller
        .passkey_person("sign the project in to an MCP server")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "sign the project in to an MCP server")?;
    let req = body.map(|Json(b)| b).unwrap_or_default();
    if let Some(back) = &req.return_to
        && !on_this_machine(back)
    {
        return Err(Error::Invalid("return_to is an address on this machine".into()).into());
    }
    let s = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::mcp::server(&**conn, &person.project_id, &name).await?
    };
    if s.sign_in != runtime::mcp::OAUTH {
        return Err(Error::Invalid(format!(
            "{name} takes keys in headers: give one at PUT /v1/mcp-servers/{name}/secrets/HEADER"
        ))
        .into());
    }
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .ok_or(Error::Invalid("no Host header".into()))?;
    let started = api
        .broker
        .mcp_sign_in_start(&runtime::broker::McpSignInStart {
            project_id: person.project_id.clone(),
            server: s.name,
            url: s.url,
            client_name: s.client_name,
            redirect: format!("http://{host}/v1/oauth/callback"),
            return_to: req.return_to,
            actor: person.actor(),
        })
        .await
        .map_err(broker_error)?;
    Ok(Json(started).into_response())
}

/// Lists an MCP server's tools again: a tool whose description changed,
/// or that is gone, leaves the catalog until a person switches it on
/// again. A person's.
pub(crate) async fn refresh_mcp_tools(
    State(api): State<Api>,
    caller: Caller,
    Path(name): Path<String>,
) -> Answer {
    let person = caller.person("list an MCP server's tools again")?;
    caller.role(people::Role::Admin, "list an MCP server's tools again")?;
    let s = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::mcp::server(&**conn, &person.project_id, &name).await?
    };
    let tools = api
        .broker
        .mcp_tools(&runtime::broker::McpServer {
            project_id: person.project_id.clone(),
            server: s.name.clone(),
            url: s.url,
        })
        .await
        .map_err(broker_error)?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let off =
        runtime::mcp::listed(&tx, &person.actor(), &person.project_id, &s.name, &tools).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "tools": tools.len(), "switched_off": off })).into_response())
}
