//! The broker (RFC 0002): the one program that reads keys. `fella-server`
//! makes and revokes grants, and asks the broker to do one connector
//! action on a grant, to put, check or remove a key a person gave, and for
//! the store's status. The broker redeems the grant, does that one thing
//! and answers the outcome, never the key.
//!
//! It is its own program, `fella-broker`, so a flaw in the server cannot
//! read a key, and so the macOS Keychain, which lets a program read
//! without asking only if the person allowed that program, has one
//! program to allow. The two speak HTTP over a Unix socket in a directory
//! only their user may open (`runtime::broker`).

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;

use agent_coffer::{Coffer, Secret, Store};
use axum::extract::{Path as UrlPath, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use deadpool_postgres::Pool;
use runtime::audit::{self, Actor, Entry};
use runtime::broker::{Checked, Key, Perform, StoreStatus};
use runtime::secrets::SecretStore;
use runtime::{connectors, web};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::UnixListener;

/// The broker's state: the store that reads, and the services it calls.
pub struct Broker {
    coffer: Coffer<SecretStore>,
    pool: Pool,
    web: web::Web,
}

/// `web.search`'s arguments, as its manifest's schema has them.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    query: String,
    #[serde(default)]
    count: Option<u32>,
    #[serde(default)]
    freshness: Option<String>,
}

impl Broker {
    /// A broker over `store`, keeping grants and the record of each use in
    /// the database `pool` reaches, searching the web through `web`.
    pub fn new(pool: Pool, store: SecretStore, web: web::Web) -> Broker {
        Broker {
            coffer: Coffer::new(store, pool.clone()),
            pool,
            web,
        }
    }

    /// Redeems `holder`'s grant to use `secret` through `tool`, and records
    /// the use as `secret.used` by the broker: the names and the grant,
    /// never the value.
    async fn redeem(
        &self,
        project_id: &str,
        holder: &str,
        tool: &str,
        secret: &str,
    ) -> Result<Secret, String> {
        let (value, grant) = self
            .coffer
            .redeem(holder, tool, secret)
            .await
            .map_err(|e| for_the_agent(tool, e))?;
        let used = async {
            let mut conn = self.pool.get().await?;
            let tx = conn.transaction().await?;
            audit::append(
                &tx,
                project_id,
                Entry {
                    actor: actor(),
                    action: "secret.used".into(),
                    target_kind: "secret".into(),
                    target_id: secret.to_string(),
                    data: audit::data(&json!({
                        "tool": tool, "holder": holder, "grant_id": grant.id, "uses": grant.uses,
                    })),
                },
            )
            .await?;
            tx.commit().await?;
            Ok::<(), runtime::Error>(())
        };
        used.await.map_err(|e| format!("recording the use: {e}"))?;
        Ok(value)
    }

    /// Does one connector action on its grant, and answers what came of
    /// it. Neither the answer nor its error holds the key.
    pub async fn perform(&self, p: &Perform) -> Result<Value, String> {
        let (connector, action) = connectors::action(&p.tool)
            .ok_or_else(|| format!("{} is not a connector action", p.tool))?;
        // The arguments are read before the grant is redeemed, so a call
        // that cannot be done is not counted as a use.
        let search: Search = match action.name {
            "web.search" => serde_json::from_value(p.arguments.clone())
                .map_err(|e| format!("web.search's arguments: {e}"))?,
            other => return Err(format!("the broker cannot do {other} yet")),
        };
        let count = search.count.unwrap_or(5);
        if !(1..=20).contains(&count) {
            return Err("count is 1 to 20".into());
        }
        if let Some(f) = &search.freshness
            && !web::FRESHNESS.contains(&f.as_str())
        {
            return Err(format!("freshness is one of {}", web::FRESHNESS.join(", ")));
        }
        let secret = connectors::secret_name(&p.project_id, connector.secrets[0]);
        let key = self
            .redeem(&p.project_id, &p.holder, &p.tool, &secret)
            .await?;
        let answer = self
            .web
            .search(&key, &search.query, count, search.freshness.as_deref())
            .await
            .map(|hits| json!({ "results": hits }));
        scrub(answer, &key)
    }

    /// Tries a project's key of `connector` against its service, once. The
    /// key is read without a grant: a person asked, and only what came of
    /// it goes back.
    pub async fn check(&self, project_id: &str, connector: &str) -> Result<Checked, String> {
        let c = connectors::find(connector).map_err(|e| e.to_string())?;
        let secret = connectors::secret_name(project_id, c.secrets[0]);
        let key = match self.coffer.store().read(&secret).await {
            Ok(v) => v,
            Err(agent_coffer::Error::NotFound(_)) => {
                return Err(format!("{}'s key is not set", c.title));
            }
            Err(e) => return Err(e.to_string()),
        };
        let outcome = match c.name {
            "web" => self
                .web
                .search(&key, "agentfellows", 1, None)
                .await
                .map(|_| "Brave Search accepts the key".to_string()),
            other => Err(format!("there is no check for {other}")),
        };
        let checked = match scrub(outcome.map(Value::String), &key) {
            Ok(Value::String(message)) => Checked { ok: true, message },
            Ok(_) => Checked {
                ok: true,
                message: String::new(),
            },
            Err(message) => Checked { ok: false, message },
        };
        Ok(checked)
    }

    /// Where the keys are kept, and whether the store can be read.
    pub async fn status(&self) -> StoreStatus {
        let store = self.coffer.store();
        let (status, detail, names) = match store.names().await {
            Ok(names) => ("ok", format!("{} key(s)", names.len()), names),
            Err(e) => ("down", e.to_string(), Vec::new()),
        };
        StoreStatus {
            describe: store.describe(),
            status: status.to_string(),
            detail,
            writable: store.writable(),
            names,
        }
    }

    /// The broker's API. An action's outcome is a `Result`, which serde
    /// writes as `{"Ok": ...}` or `{"Err": "why"}`.
    pub fn router(self) -> Router {
        Router::new()
            .route("/v1/store", get(store_status))
            .route("/v1/store/{name}", put(store_put).delete(store_remove))
            .route("/v1/check/{project}/{connector}", post(check_connector))
            .route("/v1/perform", post(perform))
            .with_state(Arc::new(self))
    }
}

/// Why a key could not be used, as the agent is told it. A missing key is
/// said plainly, as the agent can work without it; a store's own failure
/// names where keys are kept, so it goes to this program's log instead.
fn for_the_agent(tool: &str, e: agent_coffer::Error) -> String {
    match e {
        agent_coffer::Error::NotFound(_) => {
            format!("{tool} has no key yet: a signed-in person gives the project its key")
        }
        agent_coffer::Error::NoGrant { .. } => e.to_string(),
        other => {
            eprintln!("fella-broker: reading the key for {tool}: {other}");
            format!("{tool}'s key could not be read; the broker's log says why")
        }
    }
}

/// Who records a use.
fn actor() -> Actor {
    Actor {
        kind: "system".into(),
        id: connectors::BROKER.into(),
    }
}

/// Takes any trace of the key out of an answer, or its error: a service
/// that echoes what it was sent cannot pass the key on.
fn scrub(answer: Result<Value, String>, key: &Secret) -> Result<Value, String> {
    let k = key.expose();
    if k.is_empty() {
        return answer;
    }
    match answer {
        Ok(v) => {
            let text = v.to_string();
            if !text.contains(k) {
                return Ok(v);
            }
            serde_json::from_str(&text.replace(k, "[key removed]"))
                .map_err(|_| "the answer held the key, and could not be cleaned".to_string())
        }
        Err(why) => Err(why.replace(k, "[key removed]")),
    }
}

type Shared = State<Arc<Broker>>;

async fn store_status(State(b): Shared) -> Json<StoreStatus> {
    Json(b.status().await)
}

async fn store_put(
    State(b): Shared,
    UrlPath(name): UrlPath<String>,
    Json(key): Json<Key>,
) -> Json<Result<(), String>> {
    let value = Secret::new(key.value);
    Json(
        b.coffer
            .store()
            .put(&name, &value)
            .await
            .map_err(|e| e.to_string()),
    )
}

async fn store_remove(
    State(b): Shared,
    UrlPath(name): UrlPath<String>,
) -> Json<Result<(), String>> {
    Json(
        b.coffer
            .store()
            .remove(&name)
            .await
            .map_err(|e| e.to_string()),
    )
}

async fn check_connector(
    State(b): Shared,
    UrlPath((project, connector)): UrlPath<(String, String)>,
) -> Json<Result<Checked, String>> {
    Json(b.check(&project, &connector).await)
}

async fn perform(State(b): Shared, Json(p): Json<Perform>) -> Json<Result<Value, String>> {
    Json(b.perform(&p).await)
}

/// Listens on `socket`. Its directory is made, or set, readable and
/// writable by its user only, before the socket is made in it, so no
/// other user can open the socket even for a moment. A socket left by a
/// broker that stopped is replaced.
pub fn bind(socket: &Path) -> Result<UnixListener, String> {
    let dir = socket
        .parent()
        .ok_or_else(|| format!("{}: a socket needs a directory", socket.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| format!("{}: {e}", dir.display()))?;
    if socket.exists() {
        std::fs::remove_file(socket).map_err(|e| format!("{}: {e}", socket.display()))?;
    }
    UnixListener::bind(socket).map_err(|e| format!("listening on {}: {e}", socket.display()))
}

/// Serves the broker on `listener` until `shutdown` finishes.
pub async fn serve(
    broker: Broker,
    listener: UnixListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), String> {
    axum::serve(listener, broker.router())
        .with_graceful_shutdown(shutdown)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_is_told_why_without_the_store() {
        let missing = for_the_agent("web.search", agent_coffer::Error::NotFound("k".into()));
        assert!(missing.contains("has no key yet"), "{missing}");
        let store = for_the_agent(
            "web.search",
            agent_coffer::Error::Store("/home/ada/.config/fella/secrets: denied".into()),
        );
        assert!(!store.contains("/home/ada"), "{store}");
    }

    #[test]
    fn a_key_never_leaves_in_an_answer() {
        let key = Secret::new("brv-123".to_string());
        let echoed = scrub(
            Ok(json!({ "results": [{ "title": "brv-123 leaked" }] })),
            &key,
        );
        assert_eq!(
            echoed.unwrap(),
            json!({ "results": [{ "title": "[key removed] leaked" }] })
        );
        assert_eq!(
            scrub(Err("bad key brv-123".into()), &key).unwrap_err(),
            "bad key [key removed]"
        );
        assert_eq!(scrub(Ok(json!(1)), &key).unwrap(), json!(1));
    }
}
