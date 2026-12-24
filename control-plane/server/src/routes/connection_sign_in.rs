//! Signing a connection in with the service's own approval page: the
//! sign-in apps, starting a sign-in and the callback.

use axum::Json;
use axum::extract::{MatchedPath, Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use runtime::Error;
use runtime::audit::{self};
use runtime::people::{self};
use serde::Deserialize;
use serde_json::{Value, json};

use super::connectors::{broker_error, named_connection, signs_in, store_state};
use crate::{Answer, Api, ApiError, Caller};

// Sign-in apps (RFC 0013): the app registered with each provider that
// people sign in to. The application built on this server gives its own,
// shipped with it; a project may set its own instead, which wins. Both are
// kept by the broker; no answer holds a secret.

/// Each provider people sign in to, its connectors, and which apps the
/// project has for it.
pub(crate) async fn list_sign_in_apps(State(api): State<Api>, caller: Caller) -> Answer {
    caller.needs("connectors:read")?;
    let status = api.broker.status().await;
    let names = status.as_ref().map(|s| s.names.clone()).unwrap_or_default();
    let has = |provider: &str, source| {
        let name = runtime::connectors::sign_in_app_name(caller.project_id(), provider, source);
        names.contains(&name)
    };
    let apps: Vec<Value> = agent_armory::catalog::signing_in()
        .into_iter()
        .map(|p| {
            let connectors: Vec<&str> = agent_armory::catalog::all()
                .iter()
                .filter(|e| e.provider.name == p.name)
                .map(|e| e.manifest.connector.name.as_str())
                .collect();
            let own = has(&p.name, runtime::connectors::AppSource::Own);
            let application = has(&p.name, runtime::connectors::AppSource::Application);
            let using = runtime::connectors::AppSource::ALL
                .into_iter()
                .find(|s| has(&p.name, *s))
                .map(|s| s.as_str());
            json!({ "provider": p.name, "title": p.title, "connectors": connectors,
                    "own": own, "application": application, "using": using })
        })
        .collect();
    Ok(Json(json!({ "apps": apps, "store": store_state(&status) })).into_response())
}

/// The provider and source a sign-in app's path names, and who may change
/// it: the project's own app is a passkey's person's alone; the
/// application's is given with its key, or by a person.
fn sign_in_app_path<'a>(
    caller: &Caller,
    provider: &'a str,
    source: &str,
) -> Result<(&'a str, runtime::connectors::AppSource), ApiError> {
    if agent_armory::catalog::signing_in()
        .iter()
        .all(|p| p.name != provider)
    {
        return Err(
            Error::NotFound(format!("no provider {provider} that people sign in to")).into(),
        );
    }
    let source = runtime::connectors::AppSource::parse(source)
        .ok_or_else(|| Error::NotFound(format!("no sign-in app {source}: own or application")))?;
    match source {
        runtime::connectors::AppSource::Own => {
            caller.passkey_person("set the project's own sign-in app")?;
        }
        runtime::connectors::AppSource::Application => {
            caller.needs("connectors:write")?;
            caller.not_device("set the application's sign-in app")?;
        }
    }
    Ok((provider, source))
}

/// Records a change to a sign-in app, without its secret.
async fn record_sign_in_app(
    api: &Api,
    caller: &Caller,
    action: &str,
    provider: &str,
    source: runtime::connectors::AppSource,
) -> Result<(), Error> {
    let mut conn = api.pool.get().await?;
    let tx = conn.transaction().await?;
    audit::append(
        &tx,
        caller.project_id(),
        audit::Entry {
            actor: caller.actor(),
            action: action.into(),
            target_kind: "sign_in_app".into(),
            target_id: provider.into(),
            data: audit::data(&json!({ "source": source.as_str() })),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Sets a provider's sign-in app; recorded only when it changes, so an
/// application may give its own at every start.
pub(crate) async fn set_sign_in_app(
    State(api): State<Api>,
    caller: Caller,
    Path((provider, source)): Path<(String, String)>,
    Json(app): Json<runtime::broker::SignInApp>,
) -> Answer {
    let (provider, source) = sign_in_app_path(&caller, &provider, &source)?;
    let id = app.client_id.trim();
    if id.is_empty() || id.len() > 512 || id.chars().any(char::is_whitespace) {
        return Err(
            Error::Invalid("client_id is the registered app's id, without spaces".into()).into(),
        );
    }
    let app = runtime::broker::SignInApp {
        client_id: id.to_string(),
        client_secret: app
            .client_secret
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty()),
    };
    let value = serde_json::to_string(&app).map_err(|e| Error::Invalid(e.to_string()))?;
    let name = runtime::connectors::sign_in_app_name(caller.project_id(), provider, source);
    let changed = api
        .broker
        .replace(&name, &agent_coffer::Secret::new(value))
        .await
        .map_err(broker_error)?;
    if changed {
        record_sign_in_app(&api, &caller, "sign_in_app.set", provider, source).await?;
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

/// Removes a provider's sign-in app. Connections signed in with it ask a
/// person to sign in again once their tokens need refreshing.
pub(crate) async fn remove_sign_in_app(
    State(api): State<Api>,
    caller: Caller,
    Path((provider, source)): Path<(String, String)>,
) -> Answer {
    let (provider, source) = sign_in_app_path(&caller, &provider, &source)?;
    let name = runtime::connectors::sign_in_app_name(caller.project_id(), provider, source);
    let names = api.broker.status().await.map_err(broker_error)?.names;
    if !names.contains(&name) {
        return Err(
            Error::NotFound(format!("no {} sign-in app for {provider}", source.as_str())).into(),
        );
    }
    api.broker.remove(&name).await.map_err(broker_error)?;
    record_sign_in_app(&api, &caller, "sign_in_app.removed", provider, source).await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct SignInRequest {
    /// Where the person goes once signed in: an address on this machine.
    #[serde(default)]
    pub(crate) return_to: Option<String>,
    /// Choose a place as they sign in, such as a Drive folder they have
    /// (RFC 0016), where the connector has a way to.
    #[serde(default)]
    pick: bool,
}

/// An address on this machine, the only kind a sign-in returns to, so the
/// server never sends a person elsewhere.
pub(crate) fn on_this_machine(url: &str) -> bool {
    reqwest::Url::parse(url).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
    })
}

/// Makes what a connection's connector makes once signed in, such as its
/// Drive folder, with the sign-in it uses and without signing in again
/// (RFC 0017): for a connection that takes another's keys, made after it
/// is added. What is made is kept with its settings. A person's alone.
pub(crate) async fn make_connection(
    State(api): State<Api>,
    caller: Caller,
    matched: MatchedPath,
    Path(name): Path<String>,
) -> Answer {
    let person = caller
        .passkey_person("make what a connection needs")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "make what a connection needs")?;
    let (k, c) = named_connection(&api, &person.project_id, &matched, &name).await?;
    if !signs_in(&c.name) {
        return Err(Error::Invalid(format!("{} takes a key, not a sign-in", k.name)).into());
    }
    let settings = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::connectors::settings_of(&**conn, &person.project_id, &k.name, &c).await?
    };
    let made = api
        .broker
        .make(&runtime::broker::Make {
            project_id: person.project_id.clone(),
            connection: k.name.clone(),
            settings: settings.clone(),
        })
        .await
        .map_err(broker_error)?;
    let mut conn = api.pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let all = if made.is_empty() {
        settings
    } else {
        let mut all = settings;
        all.extend(made.clone());
        runtime::connectors::set_settings(
            &tx,
            &person.actor(),
            &person.project_id,
            &k.name,
            &c,
            &all,
        )
        .await?
    };
    audit::append(
        &tx,
        &person.project_id,
        audit::Entry {
            actor: person.actor(),
            action: "connection.made".into(),
            target_kind: "connection".into(),
            target_id: k.name.clone(),
            data: audit::data(&json!({ "made": made, "keys_from": k.keys_from })),
        },
    )
    .await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(Json(json!({ "connection": k.name, "made": made, "settings": all })).into_response())
}

/// Begins a person's sign-in to a connection's service (RFC 0013): the
/// service's own page, to open in their browser. A person's alone.
pub(crate) async fn sign_in(
    State(api): State<Api>,
    caller: Caller,
    headers: HeaderMap,
    matched: MatchedPath,
    Path(name): Path<String>,
    body: Option<Json<SignInRequest>>,
) -> Answer {
    let person = caller
        .passkey_person("sign the project in to a service")
        .map(|(p, _)| p)?;
    caller.role(people::Role::Admin, "sign the project in to a service")?;
    let req = body.map(|Json(b)| b).unwrap_or_default();
    if let Some(back) = &req.return_to
        && !on_this_machine(back)
    {
        return Err(Error::Invalid("return_to is an address on this machine".into()).into());
    }
    let (k, c) = named_connection(&api, &person.project_id, &matched, &name).await?;
    if !signs_in(&c.name) {
        return Err(Error::Invalid(format!("{} takes a key, not a sign-in", k.name)).into());
    }
    let settings = {
        let conn = api.pool.get().await.map_err(Error::from)?;
        runtime::connectors::settings_of(&**conn, &person.project_id, &k.name, &c).await?
    };
    // The service sends the person back to this server, as the browser
    // reaches it.
    let host = headers
        .get(axum::http::header::HOST)
        .and_then(|h| h.to_str().ok())
        .ok_or(Error::Invalid("no Host header".into()))?;
    let started = api
        .broker
        .sign_in_start(&runtime::broker::SignInStart {
            project_id: person.project_id.clone(),
            connection: k.name.clone(),
            connector: c.name.to_string(),
            settings,
            redirect: format!("http://{host}/v1/oauth/callback"),
            return_to: req.return_to,
            actor: person.actor(),
            pick: req.pick,
        })
        .await
        .map_err(broker_error)?;
    Ok(Json(started).into_response())
}

#[derive(Deserialize)]
pub(crate) struct Callback {
    #[serde(default)]
    state: String,
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    error: Option<String>,
    /// Every other parameter, such as what a sign-in that picks chose.
    #[serde(flatten)]
    returned: std::collections::BTreeMap<String, String>,
}

/// The service's answer to a sign-in: the code for tokens, kept by the
/// broker, recorded as the connection's key set by the person who began
/// it; then back to where they began, or a page saying it is done.
pub(crate) async fn oauth_callback(State(api): State<Api>, Query(c): Query<Callback>) -> Response {
    let page = |title: &str, words: &str| {
        let html = format!(
            "<!doctype html><meta charset=utf-8><title>{title}</title>\
             <body style=\"font:16px system-ui;margin:3em\"><h1>{title}</h1><p>{words}</p></body>"
        );
        (
            [(axum::http::header::CONTENT_TYPE, "text/html; charset=utf-8")],
            html,
        )
            .into_response()
    };
    let Some(code) = c.code else {
        let why = c.error.unwrap_or_else(|| "no code came back".into());
        return page(
            "Not signed in",
            &format!("The service said: {}", escape(&why)),
        );
    };
    let done = match api
        .broker
        .sign_in_finish(&runtime::broker::SignInFinish {
            state: c.state,
            code,
            returned: c.returned,
        })
        .await
    {
        Ok(done) => done,
        Err(why) => return page("Not signed in", &escape(&why)),
    };
    let recorded = async {
        let mut conn = api.pool.get().await?;
        let tx = conn.transaction().await?;
        // An MCP server's tools, as it listed them once signed in: each
        // off until a person switches it on.
        if let Some(tools) = &done.mcp_tools {
            runtime::mcp::listed(&tx, &done.actor, &done.project_id, &done.connection, tools)
                .await?;
        }
        // What the sign-in made, such as the folder its actions are kept
        // to, kept with the connection's other settings.
        if !done.settings.is_empty() {
            let c = runtime::connectors::find_in(&*tx, &done.project_id, &done.connector).await?;
            let mut all =
                runtime::connectors::settings_of(&*tx, &done.project_id, &done.connection, &c)
                    .await?;
            all.extend(done.settings.clone());
            runtime::connectors::set_settings(
                &tx,
                &done.actor,
                &done.project_id,
                &done.connection,
                &c,
                &all,
            )
            .await?;
        }
        // Signed in again: a lapse and its notice end (RFC 0016).
        runtime::upkeep::clear(&tx, &done.project_id, &done.connection).await?;
        audit::append(
            &tx,
            &done.project_id,
            audit::Entry {
                actor: done.actor.clone(),
                action: "secret.set".into(),
                target_kind: "secret".into(),
                target_id: done.secret.clone(),
                data: audit::data(&json!({
                    "connection": done.connection, "signed_in": true,
                })),
            },
        )
        .await?;
        tx.commit().await?;
        Ok::<(), Error>(())
    };
    if let Err(e) = recorded.await {
        return page("Signed in, not recorded", &escape(&e.to_string()));
    }
    match done.return_to {
        Some(back) => {
            let sep = if back.contains('?') { '&' } else { '?' };
            axum::response::Redirect::to(&format!("{back}{sep}signed_in={}", done.connection))
                .into_response()
        }
        None => page("Signed in", "You can close this tab."),
    }
}

/// Text made safe to put in a page.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}
