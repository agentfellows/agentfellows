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

use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::{Arc, Mutex};

use agent_coffer::{Coffer, Secret, Store};
use axum::extract::{Path as UrlPath, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use deadpool_postgres::Pool;
use runtime::audit::{self, Actor, Entry};
use runtime::broker::{Checked, Key, Perform, StoreStatus};
use runtime::secrets::SecretStore;
use runtime::{bluesky, connectors, github, web};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::net::UnixListener;

/// A key `fella-broker run` puts in a program's environment: the variable,
/// the `models` connection's key, and whether the program cannot start
/// without it (`--env`) or takes it only when the project has it
/// (`--env-if-set`), as one agent service in front of every provider does.
#[derive(Clone, Debug, PartialEq)]
pub struct Wanted {
    pub var: String,
    pub secret: String,
    pub required: bool,
}

/// The broker's state: the store that reads, and the services it calls.
pub struct Broker {
    coffer: Coffer<SecretStore>,
    pool: Pool,
    /// Searching through each engine, and reading pages.
    brave: web::Web,
    deepseek: web::Web,
    anthropic: web::Web,
    pages: web::Web,
    /// Bluesky accounts, by server and handle, each with the limiter every
    /// use of it shares, as only the broker signs in.
    accounts: Mutex<HashMap<(String, String), bluesky::Account>>,
    /// Each model provider's key, with the provider's name and the address
    /// that lists its models, to try a key.
    providers: HashMap<&'static str, (&'static str, String)>,
    http: reqwest::Client,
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

/// `web.fetch`'s.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fetch {
    url: String,
}

/// `bluesky.search`'s.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlueskySearch {
    query: String,
    #[serde(default)]
    limit: Option<u32>,
}

/// `bluesky.post`'s.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BlueskyPost {
    text: String,
    #[serde(default)]
    url: Option<String>,
}

/// `github.comment`'s.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GithubComment {
    number: i64,
    body: String,
}

/// `github.edit_comment`'s.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GithubEditComment {
    id: i64,
    body: String,
}

/// `github.set_state`'s.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct GithubSetState {
    number: i64,
    #[serde(default)]
    closed_as: Option<String>,
}

/// The engine a web key is for.
fn engine_of(secret: &str) -> Option<web::Engine> {
    [
        web::Engine::Brave,
        web::Engine::DeepSeek,
        web::Engine::Anthropic,
    ]
    .into_iter()
    .find(|e| e.secret() == secret)
}

/// The keys a search may use, in the order tried: the one engine the
/// connection's setting `engine` names, or with `auto`, its default, every
/// key of the connector in its order, a model provider's before Brave's.
fn search_keys(
    settings: &Map<String, Value>,
    secrets: &[&'static str],
) -> Result<Vec<&'static str>, String> {
    match settings.get("engine").and_then(Value::as_str) {
        None | Some("" | "auto") => Ok(secrets.to_vec()),
        Some(name) => web::Engine::from_name(name)
            .map(|e| vec![e.secret()])
            .ok_or_else(|| {
                format!("the web's engine is {name:?}: it is auto, deepseek, anthropic or brave")
            }),
    }
}

impl Broker {
    /// A broker over `store`, keeping grants and the record of each use in
    /// the database `pool` reaches, reaching each service at its own
    /// address.
    pub fn new(pool: Pool, store: SecretStore) -> Broker {
        let engine = |e: web::Engine| web::Web::new(e, e.default_url());
        Broker {
            coffer: Coffer::new(store, pool.clone()),
            pool,
            brave: engine(web::Engine::Brave),
            deepseek: engine(web::Engine::DeepSeek),
            anthropic: engine(web::Engine::Anthropic),
            pages: engine(web::Engine::Brave),
            accounts: Mutex::new(HashMap::new()),
            providers: HashMap::from([
                (
                    "anthropic_api_key",
                    (
                        "Anthropic",
                        "https://api.anthropic.com/v1/models".to_string(),
                    ),
                ),
                (
                    "deepseek_api_key",
                    ("DeepSeek", "https://api.deepseek.com/models".to_string()),
                ),
                (
                    "openai_api_key",
                    ("OpenAI", "https://api.openai.com/v1/models".to_string()),
                ),
            ]),
            http: reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .expect("an HTTP client"),
        }
    }

    /// The same, listing a provider's models at `url` to try its key: a
    /// stand-in in tests.
    pub fn with_provider_url(mut self, secret: &'static str, url: &str) -> Broker {
        if let Some(p) = self.providers.get_mut(secret) {
            p.1 = url.to_string();
        }
        self
    }

    /// The same, searching through `engine` at `url`: a stand-in in tests.
    pub fn with_search_url(mut self, engine: web::Engine, url: &str) -> Broker {
        let w = web::Web::new(engine, url);
        match engine {
            web::Engine::Brave => self.brave = w,
            web::Engine::DeepSeek => self.deepseek = w,
            web::Engine::Anthropic => self.anthropic = w,
        }
        self
    }

    /// Where `engine`'s searches go.
    fn engine(&self, engine: web::Engine) -> &web::Web {
        match engine {
            web::Engine::Brave => &self.brave,
            web::Engine::DeepSeek => &self.deepseek,
            web::Engine::Anthropic => &self.anthropic,
        }
    }

    /// The same, reading pages on this machine too: for tests, whose pages
    /// are served on 127.0.0.1. Nothing else should.
    pub fn reading_private_pages(mut self) -> Broker {
        self.pages.allow_private = true;
        self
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

    /// The connector's key the project has set, by its name in the store:
    /// the first set, for a connector any one of whose keys is enough.
    async fn key_name(
        &self,
        project_id: &str,
        connection: &str,
        c: &connectors::Connector,
        tool: &str,
    ) -> Result<(String, &'static str), String> {
        if !c.one_key {
            let secret = c.secrets[0];
            return Ok((
                connectors::stored_secret_name(project_id, connection, c.name, secret),
                secret,
            ));
        }
        self.first_key_set(project_id, connection, c, tool, &c.secrets)
            .await
    }

    /// The first of `secrets` the project has set, by its name in the store.
    async fn first_key_set(
        &self,
        project_id: &str,
        connection: &str,
        c: &connectors::Connector,
        tool: &str,
        secrets: &[&'static str],
    ) -> Result<(String, &'static str), String> {
        let names = self.coffer.store().names().await.map_err(|e| {
            eprintln!("fella-broker: listing the keys for {tool}: {e}");
            format!("{tool}'s key could not be read; the broker's log says why")
        })?;
        secrets
            .iter()
            .map(|s| {
                (
                    connectors::stored_secret_name(project_id, connection, c.name, s),
                    *s,
                )
            })
            .find(|(name, _)| names.contains(name))
            .ok_or_else(|| {
                format!("{tool} has no key yet: a signed-in person gives the project its key")
            })
    }

    /// The repository the settings name, with the API it is reached at.
    fn repo(settings: &Map<String, Value>) -> Result<github::Repo, String> {
        let repo = settings.get("repo").and_then(Value::as_str).ok_or(
            "GitHub's repository is not set: the project sets it in the connection's settings",
        )?;
        let (owner, name) = connectors::parse_repo(repo)
            .ok_or("the repository is owner/name, such as agentfellows/desk")?;
        let api = settings
            .get("api")
            .and_then(Value::as_str)
            .unwrap_or(connectors::DEFAULT_GITHUB_API);
        Ok(github::Repo {
            owner: owner.into(),
            name: name.into(),
            api_url: api.trim_end_matches('/').into(),
            author: String::new(),
        })
    }

    /// The Bluesky account the settings name, shared by every use of it.
    fn account(&self, settings: &Map<String, Value>) -> Result<bluesky::Account, String> {
        let handle = settings.get("handle").and_then(Value::as_str).ok_or(
            "Bluesky's handle is not set: the project sets it in the connector's settings",
        )?;
        let pds = settings
            .get("pds")
            .and_then(Value::as_str)
            .unwrap_or(bluesky::DEFAULT_PDS);
        let mut accounts = self.accounts.lock().expect("the accounts' lock");
        Ok(accounts
            .entry((pds.to_string(), handle.to_string()))
            .or_insert_with(|| bluesky::Account::new(handle, pds))
            .clone())
    }

    /// Gives every key a project set earlier the name it has now (RFC 0009),
    /// `<project id>-<secret>` or `<project id>-<connection>-<secret>` to
    /// `<project id>-<connection>-<secret>`, where a model provider's key
    /// that another connector takes too is kept under the `models`
    /// connection ([`connectors::key_connection`]). Each is recorded as
    /// `secret.renamed`, with the names and never the value. Run at each
    /// start, it finds nothing to do once the keys are renamed. A key
    /// already under its new name is not overwritten: the old one stays
    /// for a person to settle. Answers how many it renamed.
    pub async fn rename_keys(&self) -> Result<usize, String> {
        let store = self.coffer.store();
        let mut names: std::collections::HashSet<String> = store
            .names()
            .await
            .map_err(|e| e.to_string())?
            .into_iter()
            .collect();
        let projects: Vec<String> = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            conn.query("SELECT id::text FROM agent_runtime.projects", &[])
                .await
                .map_err(|e| e.to_string())?
                .iter()
                .map(|r| r.get(0))
                .collect()
        };
        let mut renamed = 0;
        for project in &projects {
            let ks = {
                let conn = self.pool.get().await.map_err(|e| e.to_string())?;
                connectors::connections(&**conn, project)
                    .await
                    .map_err(|e| e.to_string())?
            };
            for k in ks {
                let c = connectors::find(&k.connector).map_err(|e| e.to_string())?;
                for secret in &c.secrets {
                    let new = connectors::stored_secret_name(project, &k.name, c.name, secret);
                    // The name before this connection's keys had its own,
                    // and the one before connections at all.
                    let mut olds = vec![connectors::secret_name(project, &k.name, secret)];
                    if k.name == c.name {
                        olds.push(connectors::legacy_secret_name(project, secret));
                    }
                    for old in olds {
                        if old == new || !names.contains(&old) || names.contains(&new) {
                            continue;
                        }
                        let value = store.read(&old).await.map_err(|e| e.to_string())?;
                        store.put(&new, &value).await.map_err(|e| e.to_string())?;
                        store.remove(&old).await.map_err(|e| e.to_string())?;
                        names.remove(&old);
                        names.insert(new.clone());
                        let owner = connectors::key_connection(&k.name, c.name, secret);
                        self.record_renamed(project, owner, secret).await?;
                        renamed += 1;
                    }
                }
            }
        }
        Ok(renamed)
    }

    /// Reads the model provider keys `wants` names, each an environment
    /// variable and a key of the `models` connection (`VAR`, `secret`),
    /// for `program`, and records `secret.handed` for each in the project's
    /// chain: the program's name and the key's, never the value (RFC
    /// 0009). A key wanted only if set is left out when the project has
    /// none, and recorded only when handed. Refuses any key that is not the `models` connector's, so a
    /// parts file cannot hand out a Bluesky password this way. Nothing is
    /// read until every name is checked, and nothing is returned unless
    /// every record was made.
    pub async fn hand_over(
        &self,
        project_id: &str,
        program: &str,
        wants: &[Wanted],
    ) -> Result<Vec<(String, Secret)>, String> {
        let models = connectors::find(connectors::MODELS).map_err(|e| e.to_string())?;
        let mut seen = std::collections::HashSet::new();
        for Wanted { var, secret, .. } in wants {
            let plain = var.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && var.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
            if !plain {
                return Err(format!("{var} is not an environment variable's name"));
            }
            if !seen.insert(var) {
                return Err(format!("{var} is given twice"));
            }
            if !models.secrets.contains(&secret.as_str()) {
                return Err(format!(
                    "{secret} is not a model provider's key; run hands out only {}",
                    models.secrets.join(", ")
                ));
            }
        }
        let mut handed = Vec::new();
        let mut recorded = Vec::new();
        for want in wants {
            let name = connectors::secret_name(project_id, connectors::MODELS, &want.secret);
            let value = match self.coffer.store().read(&name).await {
                Ok(v) => v,
                // A key asked for only if set is left out, so one program
                // can serve every provider whose key the project has.
                Err(agent_coffer::Error::NotFound(_)) if !want.required => continue,
                Err(agent_coffer::Error::NotFound(_)) => {
                    return Err(format!("{} is not set for this project", want.secret));
                }
                Err(e) => return Err(e.to_string()),
            };
            handed.push((want.var.clone(), value));
            recorded.push(want);
        }
        let program = std::path::Path::new(program)
            .file_name()
            .map_or(program.to_string(), |n| n.to_string_lossy().into_owned());
        let recorded = async {
            let mut conn = self.pool.get().await?;
            let tx = conn.transaction().await?;
            runtime::keys::project(&*tx, project_id).await?;
            for Wanted { var, secret, .. } in recorded {
                audit::append(
                    &tx,
                    project_id,
                    Entry {
                        actor: actor(),
                        action: "secret.handed".into(),
                        target_kind: "secret".into(),
                        target_id: secret.clone(),
                        data: audit::data(&json!({
                            "connection": connectors::MODELS, "program": program, "env": var,
                        })),
                    },
                )
                .await?;
            }
            tx.commit().await?;
            Ok::<(), runtime::Error>(())
        };
        recorded
            .await
            .map_err(|e| format!("recording what was handed: {e}"))?;
        Ok(handed)
    }

    /// Records one key's rename in the project's chain: the connection and
    /// the manifest's name, never the value.
    async fn record_renamed(
        &self,
        project_id: &str,
        connection: &str,
        secret: &str,
    ) -> Result<(), String> {
        let done = async {
            let mut conn = self.pool.get().await?;
            let tx = conn.transaction().await?;
            audit::append(
                &tx,
                project_id,
                Entry {
                    actor: actor(),
                    action: "secret.renamed".into(),
                    target_kind: "secret".into(),
                    target_id: secret.to_string(),
                    data: audit::data(&json!({ "connection": connection })),
                },
            )
            .await?;
            tx.commit().await?;
            Ok::<(), runtime::Error>(())
        };
        done.await.map_err(|e| format!("recording the rename: {e}"))
    }

    /// Does one connector action on its grant, and answers what came of
    /// it. Neither the answer nor its error holds a key. The arguments are
    /// read before a grant is redeemed, so a call that cannot be done is
    /// not counted as a use.
    pub async fn perform(&self, p: &Perform) -> Result<Value, String> {
        let found = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            connectors::resolve(&**conn, &p.project_id, &p.tool)
                .await
                .map_err(|e| e.to_string())?
        };
        let connectors::Resolved {
            connection,
            connector,
            action,
        } = found.ok_or_else(|| format!("{} is not a connector action", p.tool))?;
        let args = |what: &str| format!("{what}'s arguments");
        match action.name {
            "web.search" => {
                let s: Search = serde_json::from_value(p.arguments.clone())
                    .map_err(|e| format!("{}: {e}", args("web.search")))?;
                self.search(p, &connection, &connector, s).await
            }
            "web.fetch" => {
                let f: Fetch = serde_json::from_value(p.arguments.clone())
                    .map_err(|e| format!("{}: {e}", args("web.fetch")))?;
                let page = self.pages.fetch(&f.url).await?;
                Ok(json!(page))
            }
            "bluesky.search" => {
                let s: BlueskySearch = serde_json::from_value(p.arguments.clone())
                    .map_err(|e| format!("{}: {e}", args("bluesky.search")))?;
                let limit = s.limit.unwrap_or(10);
                if !(1..=25).contains(&limit) {
                    return Err("limit is 1 to 25".into());
                }
                let account = self.account(&p.settings)?;
                let (secret, _) = self
                    .key_name(&p.project_id, &connection, &connector, &p.tool)
                    .await?;
                let key = self
                    .redeem(&p.project_id, &p.holder, &p.tool, &secret)
                    .await?;
                let found = account
                    .search(&key, &s.query, limit)
                    .await
                    .map(|posts| json!({ "posts": posts }));
                scrub(found, &key)
            }
            "bluesky.post" => {
                let post: BlueskyPost = serde_json::from_value(p.arguments.clone())
                    .map_err(|e| format!("{}: {e}", args("bluesky.post")))?;
                let text = post.text.trim();
                if text.is_empty() || text.chars().count() > 300 {
                    return Err("a post is 1 to 300 characters".into());
                }
                let account = self.account(&p.settings)?;
                // The card is drawn from the page itself, read here.
                let embed = match &post.url {
                    Some(url) => {
                        let page = self.pages.fetch(url).await?;
                        Some(bluesky::Embed::Link {
                            url: url.clone(),
                            title: page.title,
                            description: page.description,
                        })
                    }
                    None => None,
                };
                let (secret, _) = self
                    .key_name(&p.project_id, &connection, &connector, &p.tool)
                    .await?;
                let key = self
                    .redeem(&p.project_id, &p.holder, &p.tool, &secret)
                    .await?;
                let posted = account
                    .post(&key, text, embed.as_ref())
                    .await
                    .map(|posted| json!(posted));
                scrub(posted, &key)
            }
            "github.issues" => {
                serde_json::from_value::<serde_json::Map<String, Value>>(p.arguments.clone())
                    .ok()
                    .filter(Map::is_empty)
                    .ok_or_else(|| format!("{}: none", args("github.issues")))?;
                let repo = Broker::repo(&p.settings)?;
                self.with_key(p, &connection, &connector, |key| async move {
                    repo.issue_nodes(&key)
                        .await
                        .map(|issues| json!({ "issues": issues }))
                })
                .await
            }
            "github.comment" => {
                let c: GithubComment = serde_json::from_value(p.arguments.clone())
                    .map_err(|e| format!("{}: {e}", args("github.comment")))?;
                let repo = Broker::repo(&p.settings)?;
                self.with_key(p, &connection, &connector, |key| async move {
                    repo.comment(&key, c.number, &c.body)
                        .await
                        .map(|id| json!({ "id": id }))
                })
                .await
            }
            "github.edit_comment" => {
                let c: GithubEditComment = serde_json::from_value(p.arguments.clone())
                    .map_err(|e| format!("{}: {e}", args("github.edit_comment")))?;
                let repo = Broker::repo(&p.settings)?;
                self.with_key(p, &connection, &connector, |key| async move {
                    repo.edit_comment(&key, c.id, &c.body)
                        .await
                        .map(|()| json!({ "id": c.id }))
                })
                .await
            }
            "github.set_state" => {
                let c: GithubSetState = serde_json::from_value(p.arguments.clone())
                    .map_err(|e| format!("{}: {e}", args("github.set_state")))?;
                if let Some(why) = &c.closed_as
                    && !["completed", "not_planned"].contains(&why.as_str())
                {
                    return Err("closed_as is completed or not_planned".into());
                }
                let repo = Broker::repo(&p.settings)?;
                self.with_key(p, &connection, &connector, |key| async move {
                    repo.set_state(&key, c.number, c.closed_as.as_deref())
                        .await
                        .map(|()| {
                            let state = if c.closed_as.is_some() {
                                "closed"
                            } else {
                                "open"
                            };
                            json!({ "number": c.number, "state": state })
                        })
                })
                .await
            }
            other => Err(format!("the broker cannot do {other} yet")),
        }
    }

    /// Redeems the grant for the connection's key, runs `act` with it, and
    /// takes any trace of the key out of what comes back.
    async fn with_key<F, Fut>(
        &self,
        p: &Perform,
        connection: &str,
        connector: &connectors::Connector,
        act: F,
    ) -> Result<Value, String>
    where
        F: FnOnce(Secret) -> Fut,
        Fut: Future<Output = Result<Value, String>>,
    {
        let (name, _) = self
            .key_name(&p.project_id, connection, connector, &p.tool)
            .await?;
        let key = self
            .redeem(&p.project_id, &p.holder, &p.tool, &name)
            .await?;
        // The action takes the key by value; this copy is dropped with it.
        let answer = act(Secret::new(key.expose().to_string())).await;
        scrub(answer, &key)
    }

    /// A web search, through the engine whose key the project has set.
    async fn search(
        &self,
        p: &Perform,
        connection: &str,
        connector: &connectors::Connector,
        s: Search,
    ) -> Result<Value, String> {
        let count = s.count.unwrap_or(5);
        if !(1..=20).contains(&count) {
            return Err("count is 1 to 20".into());
        }
        if let Some(f) = &s.freshness
            && !web::FRESHNESS.contains(&f.as_str())
        {
            return Err(format!("freshness is one of {}", web::FRESHNESS.join(", ")));
        }
        let candidates = search_keys(&p.settings, &connector.secrets)?;
        let (secret, plain) = self
            .first_key_set(&p.project_id, connection, connector, &p.tool, &candidates)
            .await
            .map_err(|why| match candidates.as_slice() {
                // A chosen engine without its key says which is missing.
                [one] if connector.secrets.len() > 1 => format!(
                    "{} is set to search with {}, and its key is not set: a signed-in person gives it",
                    p.tool,
                    engine_of(one).map_or(*one, web::Engine::name)
                ),
                _ => why,
            })?;
        let engine = match engine_of(plain) {
            Some(e) => self.engine(e),
            None => return Err(format!("{plain} names no search engine")),
        };
        let key = self
            .redeem(&p.project_id, &p.holder, &p.tool, &secret)
            .await?;
        let answer = engine
            .search(&key, &s.query, count, s.freshness.as_deref())
            .await
            .map(|hits| json!({ "results": hits }));
        scrub(answer, &key)
    }

    /// Tries a project's key `secret` of the connection `connection`
    /// against its service, once. The key is read without a grant: a
    /// person asked, and only what came of it goes back.
    pub async fn check(
        &self,
        project_id: &str,
        connection: &str,
        secret: &str,
        settings: &Map<String, Value>,
    ) -> Result<Checked, String> {
        let (_, c) = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            connectors::connection(&**conn, project_id, connection)
                .await
                .map_err(|e| e.to_string())?
        };
        let plain = *c
            .secrets
            .iter()
            .find(|s| **s == secret)
            .ok_or_else(|| format!("{} has no key {secret}", c.title))?;
        let secret = connectors::stored_secret_name(project_id, connection, c.name, plain);
        let key = match self.coffer.store().read(&secret).await {
            Ok(v) => v,
            Err(agent_coffer::Error::NotFound(_)) => {
                return Err(format!("{}'s key is not set", c.title));
            }
            Err(e) => return Err(e.to_string()),
        };
        let outcome: Result<String, String> = match (c.name, engine_of(plain)) {
            ("web", Some(engine)) => {
                let w = self.engine(engine);
                w.search(&key, "agentfellows", 1, None)
                    .await
                    .map(|_| format!("{} accepts the key", engine.name()))
            }
            ("bluesky", _) => match self.account(settings) {
                Ok(account) => account
                    .check(&key)
                    .await
                    .map(|handle| format!("signed in to Bluesky as @{handle}")),
                Err(why) => Err(why),
            },
            ("models", _) => self.check_provider(plain, &key).await,
            ("github", _) => match Broker::repo(settings) {
                Ok(repo) => repo.check(&key).await.map(|can_write| {
                    format!(
                        "GitHub accepts the token for {}, {}",
                        repo.full_name(),
                        if can_write {
                            "which it may write"
                        } else {
                            "which it may only read"
                        }
                    )
                }),
                Err(why) => Err(why),
            },
            (other, _) => Err(format!("there is no check for {other}")),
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

    /// Asks a model provider whether it accepts the key, by listing its
    /// models, which costs nothing.
    async fn check_provider(&self, secret: &str, key: &Secret) -> Result<String, String> {
        let (title, url) = self
            .providers
            .get(secret)
            .ok_or_else(|| format!("there is no check for {secret}"))?;
        let mut req = self.http.get(url);
        req = if secret == "anthropic_api_key" {
            req.header("x-api-key", key.expose())
                .header("anthropic-version", "2023-06-01")
        } else {
            req.bearer_auth(key.expose())
        };
        let resp = req
            .send()
            .await
            .map_err(|e| format!("{title}: {}", e.without_url()))?;
        if resp.status().is_success() {
            Ok(format!("{title} accepts the key"))
        } else {
            Err(format!("{title} answered {}", resp.status()))
        }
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

/// What a check is sent: the key to try and the connection's settings in
/// the project.
#[derive(Deserialize)]
struct CheckRequest {
    secret: String,
    #[serde(default)]
    settings: Map<String, Value>,
}

async fn check_connector(
    State(b): Shared,
    UrlPath((project, connector)): UrlPath<(String, String)>,
    Json(req): Json<CheckRequest>,
) -> Json<Result<Checked, String>> {
    Json(
        b.check(&project, &connector, &req.secret, &req.settings)
            .await,
    )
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

    #[test]
    fn a_search_takes_the_engine_the_setting_names() {
        let secrets = [
            "deepseek_api_key",
            "anthropic_api_key",
            "brave_search_api_key",
        ];
        let set = |v: Value| -> Map<String, Value> {
            let mut m = Map::new();
            m.insert("engine".into(), v);
            m
        };
        // Unset or auto: every key, a model provider's first.
        assert_eq!(search_keys(&Map::new(), &secrets).unwrap(), secrets);
        assert_eq!(search_keys(&set(json!("auto")), &secrets).unwrap(), secrets);
        // Named: that engine's key alone.
        assert_eq!(
            search_keys(&set(json!("brave")), &secrets).unwrap(),
            ["brave_search_api_key"]
        );
        assert_eq!(
            search_keys(&set(json!("anthropic")), &secrets).unwrap(),
            ["anthropic_api_key"]
        );
        assert!(
            search_keys(&set(json!("google")), &secrets)
                .unwrap_err()
                .contains("auto, deepseek, anthropic or brave")
        );
        assert_eq!(engine_of("anthropic_api_key"), Some(web::Engine::Anthropic));
    }
}
