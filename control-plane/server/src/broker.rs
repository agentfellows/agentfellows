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

use std::borrow::Cow;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent_coffer::{Coffer, Secret, Store};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use deadpool_postgres::Pool;
use runtime::audit::{self, Actor, Entry};
use runtime::broker::{
    ChangesSince, Checked, FILE_BYTES, FileAdd, FileGet, Key, KnowledgeMove, KnowledgePlace,
    KnowledgeRead, KnowledgeRemove, KnowledgeText, KnowledgeVersions, KnowledgeWrite, KnownFile,
    Make, McpServer, McpSignInStart, Perform, SignInApp, SignInFinish, SignInStart, SignInStarted,
    SignedIn, StoreStatus,
};
use runtime::secrets::SecretStore;
use runtime::{bluesky, connectors, github, web};

use crate::place::Place;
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

/// The `User-Agent` the broker's calls to services carry; GitHub needs one.
const BROKER_AGENT: &str = "fella-broker";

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
    /// Runs the actions of connectors written as data (RFC 0013).
    armory: agent_armory::Engine<agent_armory::Http>,
    /// Sign-ins begun and not yet finished, by their state (RFC 0013).
    sign_ins: Mutex<HashMap<String, Pending>>,
    /// One refresh of a connection's tokens at a time.
    refreshing: tokio::sync::Mutex<()>,
    /// Reaches MCP servers (RFC 0013 step 4).
    mcp: agent_armory::mcp::Mcp,
    /// Where programs run and what they may never reach (RFC 0018).
    places: Places,
    /// Each run's copy of a program, by project, server and holder, each
    /// started at its first call.
    programs: Mutex<HashMap<(String, String, String), Copy>>,
    /// Stand-ins for tests: each OAuth 2 provider's token and revocation
    /// addresses, and each connector's base.
    oauth_at: Option<String>,
    bases: HashMap<String, String>,
    /// The model provider and key the relay sends sandbox hosts' model
    /// calls to (RFC 0062, section 4b); none until the operator sets them.
    relay: Option<crate::relay::Relay>,
}

/// A run's copy of a program: none until its first call starts it.
type Copy = Arc<tokio::sync::Mutex<Option<agent_armory::program::Running>>>;

/// Where the programs the broker starts run (RFC 0018).
#[derive(Clone, Debug)]
pub struct Places {
    /// The user's home, denied to a program but for its folders.
    pub user_home: PathBuf,
    /// Each program's own home is a folder of this, by project and server.
    pub programs: PathBuf,
    /// Paths no program may reach, even in a folder it was given: the
    /// broker's socket and keys, and what `FELLA_PROGRAMS_NEVER` adds.
    pub never: Vec<PathBuf>,
    /// The `PATH` a program's command is looked for on.
    pub search: String,
    /// How often copies whose runs ended are looked for.
    pub sweep: std::time::Duration,
}

impl Places {
    /// From the broker's environment: `HOME`, `FELLA_PROGRAMS_DIR`
    /// (default `~/.local/share/fella/programs`), `FELLA_PROGRAMS_NEVER`
    /// (paths separated by `:`), the socket's folder, the secrets file,
    /// `~/.fella` and `~/.config/fella`.
    pub fn from_env() -> Places {
        let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()));
        let var = |n: &str| std::env::var(n).ok().filter(|v| !v.trim().is_empty());
        let programs = var("FELLA_PROGRAMS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share/fella/programs"));
        let mut never = vec![home.join(".fella"), home.join(".config/fella")];
        if let Ok(socket) = runtime::broker::default_socket()
            && let Some(dir) = socket.parent()
        {
            never.push(dir.to_path_buf());
        }
        if let Some(f) = var("FELLA_SECRETS_FILE") {
            never.push(f.into());
        }
        if let Some(more) = var("FELLA_PROGRAMS_NEVER") {
            never.extend(std::env::split_paths(&more));
        }
        Places {
            user_home: home,
            programs,
            never,
            search: var("PATH")
                .unwrap_or_else(|| "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin".into()),
            sweep: std::time::Duration::from_secs(15),
        }
    }

    /// Where `server` of `project_id` runs.
    fn confine(&self, project_id: &str, server: &str) -> agent_armory::program::Confine {
        agent_armory::program::Confine {
            user_home: self.user_home.clone(),
            home: self.programs.join(project_id).join(server),
            never: self.never.clone(),
        }
    }
}

/// A sign-in begun: what proves the service's answer is for it, which
/// never leaves the broker, and where it goes once done.
struct Pending {
    project_id: String,
    connection: String,
    connector: String,
    verifier: String,
    redirect: String,
    return_to: Option<String>,
    actor: Actor,
    client_id: String,
    /// The connection's settings when it began, for what follows sign-in.
    settings: Map<String, Value>,
    /// For an MCP server: its address and how it is signed in to.
    mcp: Option<McpPending>,
    /// The person chooses a place as they sign in (RFC 0016).
    pick: bool,
    began: std::time::Instant,
}

/// An MCP server's sign-in begun.
struct McpPending {
    url: String,
    oauth: agent_armory::manifest::OAuth2,
    client_secret: Option<String>,
}

/// An MCP server's client registration, as the broker keeps it: the
/// client, and the return address it was registered with.
#[derive(serde::Serialize, Deserialize)]
struct McpClient {
    client_id: String,
    #[serde(default)]
    client_secret: Option<String>,
    redirect: String,
}

/// How long a person has to approve on the service's page.
const SIGN_IN_MINUTES: u64 = 10;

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
fn search_keys(settings: &Map<String, Value>, secrets: &[String]) -> Result<Vec<String>, String> {
    match settings.get("engine").and_then(Value::as_str) {
        None | Some("" | "auto") => Ok(secrets.to_vec()),
        Some(name) => web::Engine::from_name(name)
            .map(|e| vec![e.secret().to_string()])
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
            armory: agent_armory::Engine::new(agent_armory::Http::new(BROKER_AGENT)),
            sign_ins: Mutex::new(HashMap::new()),
            refreshing: tokio::sync::Mutex::new(()),
            mcp: agent_armory::mcp::Mcp::new(BROKER_AGENT).expect("an MCP client"),
            places: Places::from_env(),
            programs: Mutex::new(HashMap::new()),
            oauth_at: None,
            bases: HashMap::new(),
            relay: None,
        }
    }

    /// The same, sending sandbox hosts' model calls to the provider at
    /// `url` with `key` (RFC 0062, section 4b).
    pub fn with_relay(mut self, url: &str, key: Secret) -> Broker {
        self.relay = Some(crate::relay::Relay::new(url, key));
        self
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

    /// The same, signing in to every OAuth 2 provider at `url` (its token
    /// address `{url}/token`, revocation `{url}/revoke`) and calling
    /// `connector` at `base`: stand-ins in tests.
    pub fn with_oauth_at(mut self, url: &str, connector: &str, base: &str) -> Broker {
        self.oauth_at = Some(url.trim_end_matches('/').to_string());
        self.bases.insert(connector.to_string(), base.to_string());
        self.armory = agent_armory::Engine::new(agent_armory::Http::new(BROKER_AGENT))
            .reaching_this_machine();
        self
    }

    /// The same, calling `connector` at `base`: a test's stand-in.
    pub fn with_base(mut self, connector: &str, base: &str) -> Broker {
        self.bases.insert(connector.to_string(), base.to_string());
        self
    }

    /// The same, running programs in `places`: a test's.
    pub fn with_places(mut self, places: Places) -> Broker {
        self.places = places;
        self
    }

    /// The same, reaching MCP servers on this machine over plain HTTP: a
    /// test's stand-ins.
    pub fn with_mcp_on_this_machine(mut self) -> Broker {
        self.mcp = self.mcp.reaching_this_machine();
        self
    }

    /// An OAuth 2 provider's addresses, or the test's stand-in's.
    fn oauth_of(&self, p: &agent_armory::Provider) -> Option<agent_armory::manifest::OAuth2> {
        let agent_armory::manifest::SignIn::OAuth2(o) = &p.sign_in else {
            return None;
        };
        let mut o = o.clone();
        if let Some(at) = &self.oauth_at {
            o.authorize = format!("{at}/authorize");
            o.token = format!("{at}/token");
            o.revoke = Some(format!("{at}/revoke"));
        }
        Some(o)
    }

    /// A connector's files: the catalogue's, borrowed for good, or the
    /// approved version of a project's own (RFC 0070), read for this call.
    /// `Cow`, "clone on write", holds either a borrowed or an owned value
    /// behind one type, so neither path copies what it need not.
    async fn entry_of(
        &self,
        project_id: &str,
        name: &str,
    ) -> Result<Option<Cow<'static, agent_armory::catalog::Entry>>, String> {
        if let Some(e) = agent_armory::catalog::find(name) {
            return Ok(Some(Cow::Borrowed(e)));
        }
        let conn = self.pool.get().await.map_err(|e| e.to_string())?;
        let found = runtime::project_connectors::in_use(&**conn, project_id, name)
            .await
            .map_err(|e| e.to_string())?;
        Ok(found.map(|(manifest, provider)| {
            Cow::Owned(agent_armory::catalog::Entry { provider, manifest })
        }))
    }

    /// A connector's manifest, with a test's stand-in base.
    fn manifest_of(&self, e: &agent_armory::catalog::Entry) -> agent_armory::Manifest {
        let mut m = e.manifest.clone();
        if let Some(base) = self.bases.get(&m.connector.name) {
            m.connector.base = base.clone();
            for a in &mut m.actions {
                if let Some(r) = &mut a.request {
                    r.base = None;
                }
            }
        }
        m
    }

    /// A provider's sign-in app in a project, from `source`.
    async fn app_from(
        &self,
        project_id: &str,
        provider: &str,
        source: connectors::AppSource,
    ) -> Option<SignInApp> {
        let name = connectors::sign_in_app_name(project_id, provider, source);
        let kept = self.coffer.store().read(&name).await.ok()?;
        match serde_json::from_str(kept.expose()) {
            Ok(app) => Some(app),
            Err(_) => {
                eprintln!("fella-broker: {name} is not a sign-in app");
                None
            }
        }
    }

    /// The app a provider's sign-in uses in a project: its own, else the
    /// application's.
    async fn sign_in_app(&self, project_id: &str, provider: &str) -> Result<SignInApp, String> {
        for source in connectors::AppSource::ALL {
            if let Some(app) = self.app_from(project_id, provider, source).await {
                return Ok(app);
            }
        }
        Err(format!(
            "no app to sign in to {provider} with: a person sets the project's own, or the application gives its own"
        ))
    }

    /// The project's app whose id is `client_id`: tokens are exchanged
    /// and refreshed only by the app they were issued to.
    async fn app_with_id(
        &self,
        project_id: &str,
        provider: &str,
        client_id: &str,
    ) -> Option<SignInApp> {
        for source in connectors::AppSource::ALL {
            if let Some(app) = self.app_from(project_id, provider, source).await
                && app.client_id == client_id
            {
                return Some(app);
            }
        }
        None
    }

    /// Begins a person's sign-in: the service's page, with a challenge
    /// whose verifier the broker keeps.
    pub async fn sign_in_start(&self, s: &SignInStart) -> Result<SignInStarted, String> {
        let e = agent_armory::catalog::find(&s.connector)
            .ok_or_else(|| format!("{} is not a connector", s.connector))?;
        let o = self
            .oauth_of(&e.provider)
            .ok_or_else(|| format!("{} is not signed in to; it takes a key", s.connector))?;
        let app = self.sign_in_app(&s.project_id, &e.provider.name).await?;
        let client = agent_armory::oauth::Client {
            id: &app.client_id,
            secret: app.client_secret.as_deref(),
        };
        // A pick adds its own parameters to the approval page, such as
        // Google's picker choosing a folder.
        let pick = if s.pick {
            let p = e.manifest.connector.pick.as_ref().ok_or_else(|| {
                format!(
                    "{} has no way to choose a place as it signs in",
                    s.connector
                )
            })?;
            p.query.clone()
        } else {
            Default::default()
        };
        let started = agent_armory::oauth::start_with(
            &o,
            client,
            &e.manifest.connector.scopes,
            &s.redirect,
            &pick,
        )?;
        let mut pending = self.sign_ins.lock().expect("the sign-ins");
        pending.retain(|_, p| p.began.elapsed().as_secs() < SIGN_IN_MINUTES * 60);
        pending.insert(
            started.state.clone(),
            Pending {
                project_id: s.project_id.clone(),
                connection: s.connection.clone(),
                connector: s.connector.clone(),
                verifier: started.verifier,
                redirect: s.redirect.clone(),
                return_to: s.return_to.clone(),
                actor: s.actor.clone(),
                client_id: app.client_id.clone(),
                settings: s.settings.clone(),
                mcp: None,
                pick: s.pick,
                began: std::time::Instant::now(),
            },
        );
        Ok(SignInStarted {
            url: started.url.to_string(),
        })
    }

    /// Finishes a sign-in: the code for tokens, kept as the connection's
    /// first key. A state not begun here, or begun too long ago, is
    /// refused.
    pub async fn sign_in_finish(&self, f: &SignInFinish) -> Result<SignedIn, String> {
        let p = {
            let mut pending = self.sign_ins.lock().expect("the sign-ins");
            pending.remove(&f.state)
        }
        .filter(|p| p.began.elapsed().as_secs() < SIGN_IN_MINUTES * 60)
        .ok_or("this sign-in is not one begun here, or took too long: begin it again")?;
        if let Some(m) = &p.mcp {
            return self.mcp_sign_in_finish(&p, m, &f.code).await;
        }
        let e = agent_armory::catalog::find(&p.connector)
            .ok_or_else(|| format!("{} is not a connector", p.connector))?;
        let o = self
            .oauth_of(&e.provider)
            .ok_or("not an OAuth 2 connector")?;
        // The app it began with, which a person may have changed since.
        let app = self
            .app_with_id(&p.project_id, &e.provider.name, &p.client_id)
            .await
            .ok_or("the app this sign-in began with is gone: begin it again")?;
        let client = agent_armory::oauth::Client {
            id: &app.client_id,
            secret: app.client_secret.as_deref(),
        };
        let tokens = agent_armory::oauth::exchange(
            &self.http,
            &o,
            client,
            &f.code,
            &p.verifier,
            &p.redirect,
        )
        .await?;
        let name = &e.manifest.connector.secrets[0];
        // Signing in from a connection that uses another's keys renews that
        // one's sign-in, the same account; what was chosen stays its own
        // (RFC 0017).
        let holder = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            runtime::upkeep::sign_in_holder(&**conn, &p.project_id, &p.connection)
                .await
                .map_err(|e| e.to_string())?
        };
        let stored = connectors::stored_secret_name(&p.project_id, &holder, &p.connector, name);
        let value = serde_json::to_string(&tokens).map_err(|e| e.to_string())?;
        self.coffer
            .store()
            .put(&stored, &Secret::new(value))
            .await
            .map_err(|e| format!("keeping the tokens: {e}"))?;
        let mut settings = Map::new();
        if p.pick {
            // The place the person chose, in place of one made for them:
            // the first the service sent back (RFC 0016).
            let pick = e
                .manifest
                .connector
                .pick
                .as_ref()
                .ok_or("this connector no longer chooses a place")?;
            let chosen = f
                .returned
                .get(&pick.returned)
                .map(String::as_str)
                .and_then(|ids| ids.split(',').map(str::trim).find(|id| !id.is_empty()))
                .ok_or("signed in, but nothing was chosen: choose again")?;
            settings.insert(pick.setting.clone(), Value::String(chosen.to_string()));
        } else {
            // What the connector makes once signed in, such as its folder.
            let m = self.manifest_of(e);
            let access = Secret::new(tokens.access_token.clone());
            let made = self
                .armory
                .after_sign_in(&m, &e.provider, &p.settings, access.expose())
                .await;
            let made = scrub(made.map(|m| json!(m)), &access)
                .map_err(|why| format!("signed in, but {why}"))?;
            if let Some([Value::String(name), Value::String(value)]) =
                made.as_array().map(Vec::as_slice)
            {
                settings.insert(name.clone(), Value::String(value.clone()));
            }
        }
        Ok(SignedIn {
            project_id: p.project_id,
            connection: p.connection,
            secret: name.clone(),
            actor: p.actor,
            return_to: p.return_to,
            connector: p.connector,
            settings,
            mcp_tools: None,
        })
    }

    /// Begins a person's sign-in to an MCP server: how is found from the
    /// server, the application registered with it once for this return
    /// address, and its approval page answered.
    pub async fn mcp_sign_in_start(&self, s: &McpSignInStart) -> Result<SignInStarted, String> {
        let found = self.mcp.discover(&s.url).await?;
        let name = runtime::mcp::secret_name(&s.project_id, &s.server, runtime::mcp::CLIENT);
        let kept: Option<McpClient> = match self.coffer.store().read(&name).await {
            Ok(v) => serde_json::from_str(v.expose()).ok(),
            Err(_) => None,
        };
        let client = match kept.filter(|c| c.redirect == s.redirect) {
            Some(c) => c,
            None => {
                let at = found.registration.as_deref().ok_or(
                    "the server lets no application register itself: it is not supported yet",
                )?;
                let r = self.mcp.register(at, &s.client_name, &s.redirect).await?;
                let c = McpClient {
                    client_id: r.client_id,
                    client_secret: r.client_secret,
                    redirect: s.redirect.clone(),
                };
                let value = serde_json::to_string(&c).map_err(|e| e.to_string())?;
                self.coffer
                    .store()
                    .put(&name, &Secret::new(value))
                    .await
                    .map_err(|e| format!("keeping the registration: {e}"))?;
                c
            }
        };
        let started = agent_armory::oauth::start(
            &found.oauth,
            agent_armory::oauth::Client {
                id: &client.client_id,
                secret: client.client_secret.as_deref(),
            },
            &found.scopes,
            &s.redirect,
        )?;
        let mut pending = self.sign_ins.lock().expect("the sign-ins");
        pending.retain(|_, p| p.began.elapsed().as_secs() < SIGN_IN_MINUTES * 60);
        pending.insert(
            started.state.clone(),
            Pending {
                project_id: s.project_id.clone(),
                connection: s.server.clone(),
                connector: "mcp".into(),
                verifier: started.verifier,
                redirect: s.redirect.clone(),
                return_to: s.return_to.clone(),
                actor: s.actor.clone(),
                client_id: client.client_id,
                settings: Map::new(),
                pick: false,
                mcp: Some(McpPending {
                    url: s.url.clone(),
                    oauth: found.oauth,
                    client_secret: client.client_secret,
                }),
                began: std::time::Instant::now(),
            },
        );
        Ok(SignInStarted {
            url: started.url.to_string(),
        })
    }

    /// Finishes an MCP server's sign-in: the tokens kept, and the tools it
    /// lists now answered for the server to keep.
    async fn mcp_sign_in_finish(
        &self,
        p: &Pending,
        m: &McpPending,
        code: &str,
    ) -> Result<SignedIn, String> {
        let tokens = agent_armory::oauth::exchange(
            self.mcp.http(),
            &m.oauth,
            agent_armory::oauth::Client {
                id: &p.client_id,
                secret: m.client_secret.as_deref(),
            },
            code,
            &p.verifier,
            &p.redirect,
        )
        .await?;
        let name = runtime::mcp::secret_name(&p.project_id, &p.connection, runtime::mcp::TOKENS);
        let value = serde_json::to_string(&tokens).map_err(|e| e.to_string())?;
        self.coffer
            .store()
            .put(&name, &Secret::new(value))
            .await
            .map_err(|e| format!("keeping the tokens: {e}"))?;
        let access = Secret::new(tokens.access_token.clone());
        let sign_in = agent_armory::mcp::SignIn::Bearer(tokens.access_token.clone());
        let tools = self.mcp.tools(&m.url, &sign_in).await;
        let tools = scrub(tools.map(|t| json!(t)), &access)
            .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
            .map_err(|why| format!("signed in, but listing its tools: {why}"))?;
        Ok(SignedIn {
            project_id: p.project_id.clone(),
            connection: p.connection.clone(),
            secret: runtime::mcp::TOKENS.into(),
            actor: p.actor.clone(),
            return_to: p.return_to.clone(),
            connector: "mcp".into(),
            settings: Map::new(),
            mcp_tools: Some(tools),
        })
    }

    /// An MCP server's tokens as `kept`, refreshed first when they are
    /// about to run out, one refresh at a time.
    async fn mcp_fresh(
        &self,
        s: &McpServer,
        kept: &Secret,
    ) -> Result<agent_armory::oauth::Tokens, String> {
        let mut tokens: agent_armory::oauth::Tokens = serde_json::from_str(kept.expose())
            .map_err(|_| format!("{}'s sign-in is unreadable: sign in again", s.server))?;
        if !tokens.expiring(60) {
            return Ok(tokens);
        }
        let _one = self.refreshing.lock().await;
        let name = runtime::mcp::secret_name(&s.project_id, &s.server, runtime::mcp::TOKENS);
        if let Ok(now) = self.coffer.store().read(&name).await
            && let Ok(t) = serde_json::from_str::<agent_armory::oauth::Tokens>(now.expose())
            && !t.expiring(60)
        {
            return Ok(t);
        }
        let again = || format!("{} needs a person to sign in again", s.server);
        let found = self.mcp.discover(&s.url).await.map_err(|_| again())?;
        let client_name = runtime::mcp::secret_name(&s.project_id, &s.server, runtime::mcp::CLIENT);
        let client: McpClient = self
            .coffer
            .store()
            .read(&client_name)
            .await
            .ok()
            .and_then(|v| serde_json::from_str(v.expose()).ok())
            .ok_or_else(again)?;
        tokens = agent_armory::oauth::refresh(
            self.mcp.http(),
            &found.oauth,
            agent_armory::oauth::Client {
                id: &client.client_id,
                secret: client.client_secret.as_deref(),
            },
            &tokens,
        )
        .await
        .map_err(|why| format!("{} ({why})", again()))?;
        let value = serde_json::to_string(&tokens).map_err(|e| e.to_string())?;
        self.coffer
            .store()
            .put(&name, &Secret::new(value))
            .await
            .map_err(|e| format!("keeping the refreshed tokens: {e}"))?;
        Ok(tokens)
    }

    /// The tools an MCP server lists now, with the project's sign-in: what
    /// a person asks for, so no grant.
    pub async fn mcp_tools(&self, s: &McpServer) -> Result<Vec<agent_armory::mcp::Tool>, String> {
        let program = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            runtime::mcp::program(&**conn, &s.project_id, &s.server)
                .await
                .map_err(|e| e.to_string())?
        };
        if let Some(program) = program {
            // A copy of its own, stopped once its tools are listed.
            let values = self
                .program_values(&s.project_id, &s.server, &program)
                .await?;
            let mut r = agent_armory::program::Running::start(
                &program.with_values(values.clone()),
                &self.places.confine(&s.project_id, &s.server),
                &self.places.search,
            )
            .await
            .map_err(|why| scrub_text(why, &values))?;
            let tools = r.tools().await;
            r.stop().await;
            return scrub_all(tools.map(|t| json!(t)), &values)
                .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()));
        }
        let server = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            runtime::mcp::server(&**conn, &s.project_id, &s.server)
                .await
                .map_err(|e| e.to_string())?
        };
        if server.sign_in == runtime::mcp::HEADER {
            // Keys a person gave, read as they asked for the tools.
            let mut values = std::collections::BTreeMap::new();
            for h in &server.headers {
                let name = runtime::mcp::secret_name(
                    &s.project_id,
                    &s.server,
                    &runtime::mcp::header_secret(h),
                );
                let kept =
                    self.coffer.store().read(&name).await.map_err(|_| {
                        format!("{} has no value for {h}: a person gives it", s.server)
                    })?;
                values.insert(h.clone(), kept.expose().to_string());
            }
            let sign_in = agent_armory::mcp::SignIn::Headers(values.clone().into_iter().collect());
            let tools = self.mcp.tools(&s.url, &sign_in).await;
            return scrub_all(tools.map(|t| json!(t)), &values)
                .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()));
        }
        let name = runtime::mcp::secret_name(&s.project_id, &s.server, runtime::mcp::TOKENS);
        let kept = self
            .coffer
            .store()
            .read(&name)
            .await
            .map_err(|_| format!("{} is not signed in to", s.server))?;
        let tokens = self.mcp_fresh(s, &kept).await?;
        let access = Secret::new(tokens.access_token.clone());
        let sign_in = agent_armory::mcp::SignIn::Bearer(tokens.access_token.clone());
        let tools = self.mcp.tools(&s.url, &sign_in).await;
        scrub(tools.map(|t| json!(t)), &access)
            .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
    }

    /// Revokes an MCP server's sign-in where it can, and forgets it and
    /// the client registration.
    pub async fn mcp_forget(&self, s: &McpServer) -> Result<(), String> {
        let tokens = runtime::mcp::secret_name(&s.project_id, &s.server, runtime::mcp::TOKENS);
        if let Ok(kept) = self.coffer.store().read(&tokens).await
            && let Ok(t) = serde_json::from_str::<agent_armory::oauth::Tokens>(kept.expose())
            && let Ok(found) = self.mcp.discover(&s.url).await
            && let Err(why) = agent_armory::oauth::revoke(self.mcp.http(), &found.oauth, &t).await
        {
            eprintln!("fella-broker: revoking {}'s sign-in: {why}", s.server);
        }
        // A program's copies stop, and its keys go with it.
        let running: Vec<(String, String, String)> = self
            .programs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .filter(|k| k.0 == s.project_id && k.1 == s.server)
            .cloned()
            .collect();
        for key in running {
            self.stop_copy(&key).await;
        }
        // A program's environment's keys, and a server's headers' values.
        let prefixes = [
            runtime::mcp::secret_name(&s.project_id, &s.server, "env_"),
            runtime::mcp::secret_name(&s.project_id, &s.server, "header_"),
        ];
        let mut names = vec![
            tokens,
            runtime::mcp::secret_name(&s.project_id, &s.server, runtime::mcp::CLIENT),
            runtime::mcp::secret_name(&s.project_id, &s.server, runtime::mcp::PROGRAM),
        ];
        if let Ok(all) = self.coffer.store().names().await {
            names.extend(
                all.into_iter()
                    .filter(|n| prefixes.iter().any(|p| n.starts_with(p.as_str()))),
            );
        }
        for name in names {
            match self.coffer.store().remove(&name).await {
                Ok(()) | Err(agent_coffer::Error::NotFound(_)) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    }

    /// One of an MCP server's tools, on a grant: the tokens redeemed,
    /// refreshed when about to run out, the call made with the access
    /// token, which no answer carries back.
    async fn perform_mcp(&self, p: &Perform, m: runtime::mcp::Resolved) -> Result<Value, String> {
        if let Some(program) = &m.program {
            return self.perform_program(p, &m, program).await;
        }
        if m.server.sign_in == runtime::mcp::HEADER {
            // Each header's value on the run's grant; no answer carries one.
            let mut values = std::collections::BTreeMap::new();
            for h in &m.server.headers {
                let name = runtime::mcp::secret_name(
                    &p.project_id,
                    &m.server.name,
                    &runtime::mcp::header_secret(h),
                );
                let kept = self
                    .redeem(&p.project_id, &p.holder, &p.tool, &name)
                    .await?;
                values.insert(h.clone(), kept.expose().to_string());
            }
            let sign_in = agent_armory::mcp::SignIn::Headers(values.clone().into_iter().collect());
            let answer = self
                .mcp
                .call(&m.server.url, &sign_in, &m.tool.tool, &p.arguments)
                .await;
            return scrub_all(answer, &values);
        }
        let name = runtime::mcp::secret_name(&p.project_id, &m.server.name, runtime::mcp::TOKENS);
        let kept = self
            .redeem(&p.project_id, &p.holder, &p.tool, &name)
            .await?;
        let s = McpServer {
            project_id: p.project_id.clone(),
            server: m.server.name.clone(),
            url: m.server.url.clone(),
        };
        let tokens = self.mcp_fresh(&s, &kept).await?;
        let access = Secret::new(tokens.access_token.clone());
        let sign_in = agent_armory::mcp::SignIn::Bearer(tokens.access_token.clone());
        let answer = self
            .mcp
            .call(&m.server.url, &sign_in, &m.tool.tool, &p.arguments)
            .await;
        scrub(scrub(answer, &kept), &access)
    }

    /// One of a program's tools (RFC 0018), on a grant: the run's copy of
    /// the program, started with its environment's keys at the run's
    /// first call, answers it. No answer carries a key back.
    async fn perform_program(
        &self,
        p: &Perform,
        m: &runtime::mcp::Resolved,
        program: &runtime::mcp::Program,
    ) -> Result<Value, String> {
        let server = &m.server.name;
        let secret = |s: &str| runtime::mcp::secret_name(&p.project_id, server, s);
        // The grant to call it, though the program never sees this key.
        self.redeem(
            &p.project_id,
            &p.holder,
            &p.tool,
            &secret(runtime::mcp::PROGRAM),
        )
        .await?;
        let mut values = std::collections::BTreeMap::new();
        for v in &program.env {
            let kept = self
                .redeem(
                    &p.project_id,
                    &p.holder,
                    &p.tool,
                    &secret(&runtime::mcp::Program::secret(v)),
                )
                .await?;
            values.insert(v.clone(), kept.expose().to_string());
        }
        let key = (p.project_id.clone(), server.clone(), p.holder.clone());
        let copy = self
            .programs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(key.clone())
            .or_default()
            .clone();
        let mut running = copy.lock().await;
        if running.is_none() {
            let started = agent_armory::program::Running::start(
                &program.with_values(values.clone()),
                &self.places.confine(&p.project_id, server),
                &self.places.search,
            )
            .await;
            match started {
                Ok(r) => *running = Some(r),
                Err(why) => {
                    drop(running);
                    self.forget_copy(&key);
                    return scrub_all(Err(why), &values);
                }
            }
        }
        let answer = match running.as_mut() {
            Some(r) => r.call(&m.tool.tool, &p.arguments).await,
            None => Err("the program is not running".into()),
        };
        // A program that stopped is started again at the next call.
        if let Err(why) = &answer
            && why.starts_with("the program stopped")
        {
            *running = None;
        }
        scrub_all(answer, &values)
    }

    fn forget_copy(&self, key: &(String, String, String)) {
        self.programs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
    }

    /// Stops each run's copy of a program whose run holds no live grant
    /// any more: it ended, or was stopped. Answers how many stopped.
    pub async fn sweep_programs(&self) -> usize {
        let keys: Vec<(String, String, String)> = self
            .programs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .keys()
            .cloned()
            .collect();
        let mut stopped = 0;
        for key in keys {
            let live = match self.pool.get().await {
                Ok(conn) => conn
                    .query_one(
                        "SELECT EXISTS (SELECT 1 FROM agent_coffer.grants
                         WHERE holder = $1 AND revoked_at IS NULL AND expires_at > now())",
                        &[&key.2],
                    )
                    .await
                    .map(|r| r.get::<_, bool>(0))
                    .unwrap_or(true),
                Err(_) => true,
            };
            if !live {
                self.stop_copy(&key).await;
                stopped += 1;
            }
        }
        stopped
    }

    async fn stop_copy(&self, key: &(String, String, String)) {
        let copy = self
            .programs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(key);
        if let Some(copy) = copy
            && let Some(r) = copy.lock().await.take()
        {
            r.stop().await;
        }
    }

    /// A program's environment, read from the store for a person's own
    /// request, such as listing its tools.
    async fn program_values(
        &self,
        project_id: &str,
        server: &str,
        program: &runtime::mcp::Program,
    ) -> Result<std::collections::BTreeMap<String, String>, String> {
        let mut values = std::collections::BTreeMap::new();
        for v in &program.env {
            let name =
                runtime::mcp::secret_name(project_id, server, &runtime::mcp::Program::secret(v));
            let kept = self
                .coffer
                .store()
                .read(&name)
                .await
                .map_err(|_| format!("{v} has no value"))?;
            values.insert(v.clone(), kept.expose().to_string());
        }
        Ok(values)
    }

    /// Revokes a connection's tokens at its service and removes them.
    pub async fn sign_out(
        &self,
        project_id: &str,
        connection: &str,
        connector: &str,
    ) -> Result<(), String> {
        let e = agent_armory::catalog::find(connector)
            .ok_or_else(|| format!("{connector} is not a connector"))?;
        let o = self
            .oauth_of(&e.provider)
            .ok_or("not an OAuth 2 connector")?;
        let stored = connectors::stored_secret_name(
            project_id,
            connection,
            connector,
            &e.manifest.connector.secrets[0],
        );
        if let Ok(kept) = self.coffer.store().read(&stored).await
            && let Ok(tokens) = serde_json::from_str::<agent_armory::oauth::Tokens>(kept.expose())
        {
            // Removed here even when the service cannot be reached; why is
            // in the log.
            if let Err(why) = agent_armory::oauth::revoke(&self.http, &o, &tokens).await {
                eprintln!("fella-broker: revoking {connection}'s tokens: {why}");
            }
        }
        match self.coffer.store().remove(&stored).await {
            Ok(()) | Err(agent_coffer::Error::NotFound(_)) => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }

    /// `tokens`, kept in the store as `name`, refreshed first when they are
    /// about to run out, one refresh at a time.
    async fn fresh(
        &self,
        project_id: &str,
        connection: &str,
        name: &str,
        mut tokens: agent_armory::oauth::Tokens,
        e: &agent_armory::catalog::Entry,
        o: &agent_armory::manifest::OAuth2,
    ) -> Result<agent_armory::oauth::Tokens, String> {
        if tokens.expiring(60) {
            let _one = self.refreshing.lock().await;
            // Another call may have refreshed them while this one waited.
            if let Ok(now) = self.coffer.store().read(name).await
                && let Ok(t) = serde_json::from_str::<agent_armory::oauth::Tokens>(now.expose())
            {
                tokens = t;
            }
            if tokens.expiring(60) {
                let app = match &tokens.client_id {
                    Some(id) => self.app_with_id(project_id, &e.provider.name, id).await,
                    None => self.sign_in_app(project_id, &e.provider.name).await.ok(),
                }
                .ok_or_else(|| {
                    format!(
                        "{connection} needs a person to sign in again: the app it signed in with is gone"
                    )
                })?;
                let client = agent_armory::oauth::Client {
                    id: &app.client_id,
                    secret: app.client_secret.as_deref(),
                };
                tokens = agent_armory::oauth::refresh(&self.http, o, client, &tokens)
                    .await
                    .map_err(|why| {
                        format!("{connection} needs a person to sign in again ({why})")
                    })?;
                let value = serde_json::to_string(&tokens).map_err(|e| e.to_string())?;
                self.coffer
                    .store()
                    .put(name, &Secret::new(value))
                    .await
                    .map_err(|e| format!("keeping the refreshed tokens: {e}"))?;
            }
        }
        Ok(tokens)
    }

    /// Makes what a connection's connector makes once signed in, such as a
    /// Drive folder, with the sign-in it uses, without signing in again
    /// (RFC 0017). Answers the settings made; none when it has them already.
    pub async fn make(&self, m: &Make) -> Result<Map<String, Value>, String> {
        let (k, c) = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            connectors::connection(&**conn, &m.project_id, &m.connection)
                .await
                .map_err(|e| e.to_string())?
        };
        let e = self
            .entry_of(&m.project_id, &c.name)
            .await?
            .ok_or_else(|| format!("{} is not a connector", c.name))?;
        let o = self
            .oauth_of(&e.provider)
            .ok_or_else(|| format!("{} does not sign in", c.title))?;
        let name = connectors::stored_secret_name(&m.project_id, k.keys(), &c.name, &c.secrets[0]);
        let kept = match self.coffer.store().read(&name).await {
            Ok(v) => v,
            Err(agent_coffer::Error::NotFound(_)) => {
                return Err(format!("{} is not signed in yet: sign in first", k.keys()));
            }
            Err(e) => return Err(e.to_string()),
        };
        let tokens: agent_armory::oauth::Tokens = serde_json::from_str(kept.expose())
            .map_err(|_| format!("{}'s sign-in is unreadable: sign in again", k.keys()))?;
        let tokens = self
            .fresh(&m.project_id, k.keys(), &name, tokens, &e, &o)
            .await?;
        let manifest = self.manifest_of(&e);
        let access = Secret::new(tokens.access_token.clone());
        let made = self
            .armory
            .after_sign_in(&manifest, &e.provider, &m.settings, access.expose())
            .await;
        let made = scrub(scrub(made.map(|m| json!(m)), &kept), &access)?;
        let mut settings = Map::new();
        if let Some([Value::String(name), Value::String(value)]) =
            made.as_array().map(Vec::as_slice)
        {
            settings.insert(name.clone(), Value::String(value.clone()));
        }
        Ok(settings)
    }

    /// What changed in a connection's place since `since` (RFC 0020): a
    /// person's or the server's own question, never an agent's, so no
    /// grant is redeemed. Without a token it only begins.
    pub async fn changes(&self, c: &ChangesSince) -> Result<Value, String> {
        let found = self
            .signed_in(&c.project_id, &c.connection, |m| {
                m.connector.changes.is_some()
            })
            .await
            .map_err(|why| {
                why.unwrap_or_else(|| format!("{} does not list its changes", c.connection))
            })?;
        let (settings, kept, key) = self.access(&c.project_id, &c.connection, &found).await?;
        let m = self.manifest_of(&found.0);
        let changed = self
            .armory
            .changes(
                &m,
                &found.0.provider,
                &settings,
                key.expose(),
                c.since.as_deref(),
            )
            .await
            .map(|ch| json!({ "changes": ch.changes, "token": ch.token }));
        scrub(scrub(changed, &kept), &key)
    }

    /// An OAuth 2 connection's action: its tokens redeemed on the grant,
    /// refreshed when they are about to run out, the access token lent to
    /// the engine for this call.
    async fn perform_signed_in(
        &self,
        p: &Perform,
        connection: &str,
        connector: &connectors::Connector,
        e: &agent_armory::catalog::Entry,
        o: &agent_armory::manifest::OAuth2,
        verb: &str,
    ) -> Result<Value, String> {
        let (name, _) = self
            .key_name(&p.project_id, connection, connector, &p.tool)
            .await?;
        let kept = self
            .redeem(&p.project_id, &p.holder, &p.tool, &name)
            .await?;
        let tokens: agent_armory::oauth::Tokens = serde_json::from_str(kept.expose())
            .map_err(|_| format!("{connection}'s sign-in is unreadable: sign in again"))?;
        let tokens = self
            .fresh(&p.project_id, connection, &name, tokens, e, o)
            .await?;
        let m = self.manifest_of(e);
        let access = Secret::new(tokens.access_token.clone());
        let answer = self
            .armory
            .perform(
                &m,
                &e.provider,
                verb,
                &p.arguments,
                &p.settings,
                access.expose(),
            )
            .await
            // The service refused a token that had not run out: revoked,
            // or the person's access taken away (RFC 0016).
            .map_err(|why| {
                if why.contains(": 401:") {
                    format!("{why}; {connection} needs a person to sign in again")
                } else {
                    why
                }
            });
        scrub(scrub(answer, &kept), &access)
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
    ) -> Result<(String, String), String> {
        if !c.one_key {
            let secret = &c.secrets[0];
            return Ok((
                connectors::stored_secret_name(project_id, connection, &c.name, secret),
                secret.clone(),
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
        secrets: &[String],
    ) -> Result<(String, String), String> {
        let names = self.coffer.store().names().await.map_err(|e| {
            eprintln!("fella-broker: listing the keys for {tool}: {e}");
            format!("{tool}'s key could not be read; the broker's log says why")
        })?;
        secrets
            .iter()
            .map(|s| {
                (
                    connectors::stored_secret_name(project_id, connection, &c.name, s),
                    s.clone(),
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
                    let new = connectors::stored_secret_name(project, &k.name, &c.name, secret);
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
                        let owner = connectors::key_connection(&k.name, &c.name, secret);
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
    /// `fella.toml` cannot hand out a Bluesky password this way. Nothing is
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
            if !models.secrets.contains(secret) {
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
        let Some(found) = found else {
            // One of an MCP server's tools (RFC 0013 step 4).
            let m = {
                let conn = self.pool.get().await.map_err(|e| e.to_string())?;
                runtime::mcp::resolve(&**conn, &p.project_id, &p.tool)
                    .await
                    .map_err(|e| e.to_string())?
            };
            return match m {
                Some(m) => self.perform_mcp(p, m).await,
                None => Err(format!("{} is not a connector action", p.tool)),
            };
        };
        // The connection only names the tool; the keys are those of the
        // connection it takes them from, or its own (RFC 0017).
        let connectors::Resolved {
            keys,
            connector,
            action,
            ..
        } = found;
        if let Some(e) = self.entry_of(&p.project_id, &connector.name).await?
            && e.manifest.connector.kind == agent_armory::manifest::Kind::Http
        {
            // The action's own name, after its connector's.
            let verb = action
                .name
                .split_once('.')
                .map_or(action.name.as_str(), |(_, verb)| verb);
            if e.manifest.action(verb).is_some_and(|a| a.file.is_some()) {
                return self.perform_saving(p, &keys, &connector, &e, verb).await;
            }
            if let Some(o) = self.oauth_of(&e.provider) {
                return self
                    .perform_signed_in(p, &keys, &connector, &e, &o, verb)
                    .await;
            }
            let m = self.manifest_of(&e);
            let e = &e;
            let m = &m;
            let engine = &self.armory;
            return self
                .with_key(p, &keys, &connector, |key| async move {
                    engine
                        .perform(
                            m,
                            &e.provider,
                            verb,
                            &p.arguments,
                            &p.settings,
                            key.expose(),
                        )
                        .await
                })
                .await;
        }
        let args = |what: &str| format!("{what}'s arguments");
        match action.name.as_str() {
            "web.search" => {
                let s: Search = serde_json::from_value(p.arguments.clone())
                    .map_err(|e| format!("{}: {e}", args("web.search")))?;
                self.search(p, &keys, &connector, s).await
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
                    .key_name(&p.project_id, &keys, &connector, &p.tool)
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
                    .key_name(&p.project_id, &keys, &connector, &p.tool)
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
            other => Err(format!("the broker cannot do {other} yet")),
        }
    }

    /// An action that answers files (RFC 0019): where they go is found
    /// first, so nothing is paid for and lost, then the files are saved
    /// there and the agent told where.
    async fn perform_saving(
        &self,
        p: &Perform,
        keys: &str,
        connector: &connectors::Connector,
        e: &agent_armory::catalog::Entry,
        verb: &str,
    ) -> Result<Value, String> {
        let (save_to, place) = self.save_place(p).await?;
        let connection = p.tool.split_once('.').map_or(p.tool.as_str(), |(c, _)| c);
        let m = self.manifest_of(e);
        let (m, engine, place, save_to) = (&m, &self.armory, &place, save_to.as_str());
        self.with_key(p, keys, connector, |key| async move {
            let done = engine
                .perform_with_files(
                    m,
                    &e.provider,
                    verb,
                    &p.arguments,
                    &p.settings,
                    key.expose(),
                )
                .await?;
            let saved = match place {
                SaveTo::Folder(folder) => {
                    save_files(folder, save_to, connection, &done.files).await?
                }
                SaveTo::Connection => {
                    self.save_into(&p.project_id, save_to, connection, &done.files)
                        .await?
                }
            };
            let mut answer = match done.answer {
                Value::Object(o) => o,
                _ => Map::new(),
            };
            answer.insert("files".into(), Value::Array(saved));
            Ok(Value::Object(answer))
        })
        .await
    }

    /// Where an action's files go, found before its request is sent so
    /// nothing is paid for and lost: the one folder the program connection
    /// `save_to` names may change, never one that holds, or is in, a path
    /// no program may reach; or a signed-in connection that takes files,
    /// such as a Drive folder (RFC 0019 step 2).
    async fn save_place(&self, p: &Perform) -> Result<(String, SaveTo), String> {
        let name = p
            .settings
            .get("save_to")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .ok_or(
                "this connection saves files and has no folder to save them in: a person sets its save_to",
            )?;
        let program = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            runtime::mcp::program(&**conn, &p.project_id, name)
                .await
                .map_err(|e| e.to_string())?
        };
        let Some(program) = program else {
            self.signed_in(&p.project_id, name, |m| m.connector.saves.is_some())
                .await
                .map_err(|why| why.unwrap_or_else(|| not_a_place(name)))?;
            return Ok((name.to_string(), SaveTo::Connection));
        };
        let folder = self.only_folder(name, &program)?;
        Ok((name.to_string(), SaveTo::Folder(folder)))
    }

    /// The one folder a program connection may change, never one that
    /// holds, or is in, a path no program may reach.
    fn only_folder(&self, name: &str, program: &runtime::mcp::Program) -> Result<PathBuf, String> {
        let [folder] = program.change.as_slice() else {
            return Err(format!(
                "{name} may change {} folders: files are kept in a connection that may change exactly one",
                program.change.len()
            ));
        };
        let folder = std::fs::canonicalize(folder)
            .map_err(|_| format!("{name}'s folder {folder} is not there"))?;
        for never in &self.places.never {
            let never = std::fs::canonicalize(never).unwrap_or_else(|_| never.clone());
            if folder.starts_with(&never) || never.starts_with(&folder) {
                return Err(format!(
                    "{name}'s folder reaches a place no program may: files are not kept there"
                ));
            }
        }
        Ok(folder)
    }

    /// A project's files place, read and written through agent-fs, so
    /// nothing outside it is reached: the one folder of the program
    /// connection `place` (RFC 0020), links included, or the bucket of the
    /// bucket connection `place` (RFC 0072), its prefix included.
    async fn knowledge_place(&self, project_id: &str, place: &str) -> Result<Place, String> {
        let conn = self.pool.get().await.map_err(|e| e.to_string())?;
        if let Some(program) = runtime::mcp::program(&**conn, project_id, place)
            .await
            .map_err(|e| e.to_string())?
        {
            return Ok(Place::Folder(agent_fs::Local::new(
                &self.only_folder(place, &program)?,
            )?));
        }
        let not_a_place =
            || format!("{place} is not a folder or bucket connection of this project");
        let (k, c) = connectors::connection(&**conn, project_id, place)
            .await
            .map_err(|_| not_a_place())?;
        if c.name != connectors::BUCKET {
            return Err(not_a_place());
        }
        let settings = connectors::settings_of(&**conn, project_id, place, &c)
            .await
            .map_err(|e| e.to_string())?;
        drop(conn);
        let text = |name: &str| {
            settings
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        // The key is read for this use and dropped with the place after it.
        let mut key = Vec::new();
        for secret in ["access_key_id", "secret_access_key"] {
            let name = connectors::stored_secret_name(project_id, k.keys(), &c.name, secret);
            match self.coffer.store().read(&name).await {
                Ok(v) => key.push(v.expose().to_string()),
                Err(agent_coffer::Error::NotFound(_)) => {
                    return Err(format!(
                        "the bucket {place} has no {secret} yet: a person gives it"
                    ));
                }
                Err(e) => return Err(e.to_string()),
            }
        }
        let [access_key_id, secret_access_key] =
            <[String; 2]>::try_from(key).map_err(|_| "the bucket's key".to_string())?;
        let s3 = agent_fs::S3::new(agent_fs::Bucket {
            endpoint: text("endpoint"),
            bucket: text("bucket"),
            prefix: text("prefix"),
            region: text("region"),
            access_key_id,
            secret_access_key,
        })
        .map_err(|why| format!("the bucket {place}: {why}"))?;
        Ok(Place::Bucket(s3))
    }

    /// Whether a files place can be reached: its top folder listed once,
    /// so a bucket's wrong key, name or prefix is told when it is chosen,
    /// not at the first upload.
    pub async fn knowledge_check(&self, k: &KnowledgePlace) -> Result<(), String> {
        use agent_fs::{Backend, Rel};
        let place = self.knowledge_place(&k.project_id, &k.place).await?;
        place
            .list(&Rel::root(), 1)
            .await
            .map(|_| ())
            .map_err(|e| format!("{}: {e}", k.place))
    }

    /// Every file of a knowledge folder, of every kind, at most
    /// [`KNOWLEDGE_FILES`]; names beginning with a dot, such as `.versions`
    /// or `.DS_Store`, are left out. The server reads only the text ones
    /// into its index (RFC 0023).
    pub async fn knowledge_scan(&self, k: &KnowledgePlace) -> Result<Vec<KnownFile>, String> {
        use agent_fs::{Backend, Kind, Rel};
        let place = self.knowledge_place(&k.project_id, &k.place).await?;
        let mut found = Vec::new();
        let mut folders = vec![Rel::root()];
        while let Some(folder) = folders.pop() {
            let (entries, more) = place
                .list(&folder, KNOWLEDGE_FILES)
                .await
                .map_err(|e| e.to_string())?;
            if more {
                return Err(format!(
                    "{folder} holds more than {KNOWLEDGE_FILES} entries"
                ));
            }
            for e in entries {
                if e.path.name().is_some_and(|n| n.starts_with('.')) {
                    continue;
                }
                match e.kind {
                    Kind::Folder => folders.push(e.path),
                    Kind::File => found.push(KnownFile {
                        path: e.path.to_string(),
                        size: e.size.unwrap_or(0),
                        modified: e.modified.unwrap_or(0),
                    }),
                }
                if found.len() > KNOWLEDGE_FILES {
                    return Err(format!(
                        "the knowledge folder holds more than {KNOWLEDGE_FILES} files"
                    ));
                }
            }
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(found)
    }

    /// The text of files of a knowledge folder, each at most a mebibyte; a
    /// file that is not text is said so, not read.
    pub async fn knowledge_read(&self, k: &KnowledgeRead) -> Result<Vec<KnowledgeText>, String> {
        use agent_fs::{Backend, Rel};
        let place = self.knowledge_place(&k.project_id, &k.place).await?;
        let mut out = Vec::new();
        for path in &k.paths {
            let read = match Rel::parse(path) {
                Ok(rel) => place
                    .read(&rel, KNOWLEDGE_BYTES)
                    .await
                    .map_err(|e| e.to_string()),
                Err(why) => Err(why),
            };
            let (text, why) = match read {
                Ok((_, true)) => (
                    None,
                    Some(format!("{path} is over {KNOWLEDGE_BYTES} bytes")),
                ),
                Ok((bytes, false)) => match String::from_utf8(bytes) {
                    Ok(t) => (Some(t), None),
                    Err(_) => (None, Some(format!("{path} is not text"))),
                },
                Err(why) => (None, Some(why)),
            };
            out.push(KnowledgeText {
                path: path.clone(),
                text,
                why,
            });
        }
        Ok(out)
    }

    /// Writes a Markdown file into a knowledge folder, its folders made; a
    /// file already there is moved to `.versions/<path>.<time>.md` first,
    /// so nothing is lost.
    pub async fn knowledge_write(&self, k: &KnowledgeWrite) -> Result<KnownFile, String> {
        use agent_fs::{Backend, Error, Rel};
        if !k.path.ends_with(".md") {
            return Err("knowledge is saved as Markdown: a path ending .md".into());
        }
        if k.text.len() > KNOWLEDGE_BYTES {
            return Err(format!("a file is at most {KNOWLEDGE_BYTES} bytes"));
        }
        let rel = Rel::parse(&k.path)?;
        if k.path.split('/').any(|s| s.starts_with('.')) {
            return Err("a name beginning with a dot is the store's own".into());
        }
        let place = self.knowledge_place(&k.project_id, &k.place).await?;
        if let Some(parent) = rel.parent() {
            place
                .make_folder(&parent)
                .await
                .map_err(|e| e.to_string())?;
        }
        match place.info(&rel).await {
            Ok(_) => {
                // Named by the second it was kept; two saves in one second
                // take the next free second, so neither is lost.
                let stem = k.path.trim_end_matches(".md");
                let now = chrono::Utc::now();
                let mut old = None;
                for later in 0..120 {
                    let stamp = (now + chrono::Duration::seconds(later)).format("%Y-%m-%d-%H%M%S");
                    let candidate = Rel::parse(&format!(".versions/{stem}.{stamp}.md"))?;
                    match place.info(&candidate).await {
                        Err(Error::NotFound(_)) => {
                            old = Some(candidate);
                            break;
                        }
                        Ok(_) => continue,
                        Err(e) => return Err(e.to_string()),
                    }
                }
                let old = old.ok_or("too many saves of this file in two minutes")?;
                if let Some(parent) = old.parent() {
                    place
                        .make_folder(&parent)
                        .await
                        .map_err(|e| e.to_string())?;
                }
                place.rename(&rel, &old).await.map_err(|e| e.to_string())?;
            }
            Err(Error::NotFound(_)) => {}
            Err(e) => return Err(e.to_string()),
        }
        place
            .write(&rel, k.text.as_bytes(), false)
            .await
            .map_err(|e| e.to_string())?;
        let e = place.info(&rel).await.map_err(|e| e.to_string())?;
        Ok(KnownFile {
            path: k.path.clone(),
            size: e.size.unwrap_or(0),
            modified: e.modified.unwrap_or(0),
        })
    }

    /// The earlier copies of a Markdown file of a knowledge folder, newest
    /// first: each `.versions/<stem>.<time>.md` that a write kept.
    pub async fn knowledge_versions(
        &self,
        k: &KnowledgeVersions,
    ) -> Result<Vec<KnownFile>, String> {
        let place = self.knowledge_place(&k.project_id, &k.place).await?;
        versions_of(&place, &k.path).await
    }

    /// Moves a file of a knowledge folder to a path not taken, its folders
    /// made, and its earlier copies with it, so a moved note keeps its
    /// history.
    pub async fn knowledge_move(&self, k: &KnowledgeMove) -> Result<KnownFile, String> {
        use agent_fs::{Backend, Error, Rel};
        for p in [&k.from, &k.to] {
            if p.split('/').any(|s| s.starts_with('.')) {
                return Err("a name beginning with a dot is the store's own".into());
            }
        }
        let (from, to) = (Rel::parse(&k.from)?, Rel::parse(&k.to)?);
        let place = self.knowledge_place(&k.project_id, &k.place).await?;
        match place.info(&to).await {
            Ok(_) => return Err(format!("{} is taken", k.to)),
            Err(Error::NotFound(_)) => {}
            Err(e) => return Err(e.to_string()),
        }
        let versions = if k.from.ends_with(".md") && k.to.ends_with(".md") {
            versions_of(&place, &k.from).await?
        } else {
            Vec::new()
        };
        if let Some(parent) = to.parent() {
            place
                .make_folder(&parent)
                .await
                .map_err(|e| e.to_string())?;
        }
        place.rename(&from, &to).await.map_err(|e| e.to_string())?;
        let (old_stem, new_stem) = (k.from.trim_end_matches(".md"), k.to.trim_end_matches(".md"));
        for v in versions {
            let Some(stamp) = v
                .path
                .strip_prefix(&format!(".versions/{old_stem}."))
                .map(str::to_string)
            else {
                continue;
            };
            let moved = Rel::parse(&format!(".versions/{new_stem}.{stamp}"))?;
            if let Some(parent) = moved.parent() {
                place
                    .make_folder(&parent)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            place
                .rename(&Rel::parse(&v.path)?, &moved)
                .await
                .map_err(|e| e.to_string())?;
        }
        let e = place.info(&to).await.map_err(|e| e.to_string())?;
        Ok(KnownFile {
            path: k.to.clone(),
            size: e.size.unwrap_or(0),
            modified: e.modified.unwrap_or(0),
        })
    }

    /// Removes an agent's own folder, `Agents/<its name>`, with everything
    /// in it, and the earlier copies of its files, for an agent a person
    /// deleted for good (RFC 0076). The only removal the broker makes: any
    /// other path is refused, whoever asks.
    pub async fn knowledge_remove(&self, k: &KnowledgeRemove) -> Result<(), String> {
        use agent_fs::{Backend, Error, Rel};
        let own = Rel::parse(&k.folder)?;
        match own.parts() {
            [agents, name] if agents == runtime::files::AGENTS && !name.starts_with('.') => {}
            _ => return Err(format!("{own} is not an agent's own folder")),
        }
        let place = self.knowledge_place(&k.project_id, &k.place).await?;
        let versions = Rel::parse(&format!(".versions/{own}"))?;
        for folder in [&own, &versions] {
            match place.remove(folder).await {
                Ok(()) | Err(Error::NotFound(_)) => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(())
    }

    /// Adds a file of any kind to a knowledge folder, its folders made,
    /// never over a file already there: a taken name is numbered, as
    /// Finder does, `brief (2).pdf`.
    pub async fn file_add(&self, a: &FileAdd, bytes: &[u8]) -> Result<KnownFile, String> {
        use agent_fs::{Backend, Error, Rel};
        if bytes.len() > FILE_BYTES {
            return Err(format!("a file is at most {} MB", FILE_BYTES >> 20));
        }
        let rel = Rel::parse(&a.path)?;
        if a.path.split('/').any(|s| s.starts_with('.')) {
            return Err("a name beginning with a dot is the store's own".into());
        }
        let name = rel.name().ok_or("a file needs a name")?.to_string();
        let place = self.knowledge_place(&a.project_id, &a.place).await?;
        let parent = rel.parent();
        if let Some(parent) = &parent {
            place.make_folder(parent).await.map_err(|e| e.to_string())?;
        }
        let (stem, ext) = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
            _ => (name.clone(), String::new()),
        };
        for n in 1..=100 {
            let path = if n == 1 {
                a.path.clone()
            } else {
                let numbered = format!("{stem} ({n}){ext}");
                match &parent {
                    Some(p) => format!("{p}/{numbered}"),
                    None => numbered,
                }
            };
            let at = Rel::parse(&path)?;
            match place.write(&at, bytes, false).await {
                Ok(()) => {
                    let e = place.info(&at).await.map_err(|e| e.to_string())?;
                    return Ok(KnownFile {
                        path,
                        size: e.size.unwrap_or(0),
                        modified: e.modified.unwrap_or(0),
                    });
                }
                Err(Error::Exists(_)) => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err(format!("{} and 99 more like it already exist", a.path))
    }

    /// A file of a knowledge folder, whole, at most `max` bytes.
    pub async fn file_get(&self, g: &FileGet) -> Result<Vec<u8>, String> {
        use agent_fs::{Backend, Rel};
        let rel = Rel::parse(&g.path)?;
        let place = self.knowledge_place(&g.project_id, &g.place).await?;
        match place.read(&rel, g.max).await {
            Ok((_, true)) => Err(format!("{} is over {} bytes", g.path, g.max)),
            Ok((bytes, false)) => Ok(bytes),
            Err(e) => Err(e.to_string()),
        }
    }

    /// The connection `name`, if its connector's manifest is `fit` and
    /// it is signed in: its connector's entry, the connection, and where
    /// its key is kept. `Err(None)` when it is not such a connection.
    async fn signed_in(
        &self,
        project_id: &str,
        name: &str,
        fit: impl Fn(&agent_armory::Manifest) -> bool,
    ) -> Result<
        (
            Cow<'static, agent_armory::catalog::Entry>,
            connectors::Connection,
            connectors::Connector,
            String,
        ),
        Option<String>,
    > {
        let (k, c) = {
            let conn = self.pool.get().await.map_err(|e| Some(e.to_string()))?;
            connectors::connection(&**conn, project_id, name)
                .await
                .map_err(|_| None)?
        };
        let e = self
            .entry_of(project_id, &c.name)
            .await
            .map_err(Some)?
            .filter(|e| fit(&e.manifest))
            .ok_or(None)?;
        let secret = connectors::stored_secret_name(project_id, k.keys(), &c.name, &c.secrets[0]);
        match self.coffer.store().read(&secret).await {
            Ok(_) => Ok((e, k, c, secret)),
            Err(agent_coffer::Error::NotFound(_)) => Err(Some(format!(
                "{name} is not signed in: a person signs it in first"
            ))),
            Err(e) => Err(Some(e.to_string())),
        }
    }

    /// A signed-in connection's settings, its kept key and the key to
    /// send: an OAuth 2 connection's access token, refreshed when it is
    /// about to run out.
    async fn access(
        &self,
        project_id: &str,
        name: &str,
        found: &(
            Cow<'static, agent_armory::catalog::Entry>,
            connectors::Connection,
            connectors::Connector,
            String,
        ),
    ) -> Result<(Map<String, Value>, Secret, Secret), String> {
        let (e, k, c, secret) = found;
        let settings = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            connectors::settings_of(&**conn, project_id, name, c)
                .await
                .map_err(|e| e.to_string())?
        };
        let kept = self
            .coffer
            .store()
            .read(secret)
            .await
            .map_err(|e| e.to_string())?;
        let key = match self.oauth_of(&e.provider) {
            Some(o) => {
                let tokens: agent_armory::oauth::Tokens = serde_json::from_str(kept.expose())
                    .map_err(|_| format!("{name}'s sign-in is unreadable: sign in again"))?;
                let tokens = self
                    .fresh(project_id, k.keys(), secret, tokens, e, &o)
                    .await?;
                Secret::new(tokens.access_token)
            }
            None => Secret::new(kept.expose().to_string()),
        };
        Ok((settings, kept, key))
    }

    /// Saves `files` into the connection `save_to`, each under a new name
    /// beginning with the connection that made it:
    /// `fal-2026-11-06-201455-1.png`. Answers each one's name, size, type
    /// and what the service answered of it, such as its address.
    async fn save_into(
        &self,
        project_id: &str,
        save_to: &str,
        made_by: &str,
        files: &[agent_armory::engine::File],
    ) -> Result<Vec<Value>, String> {
        let found = self
            .signed_in(project_id, save_to, |m| m.connector.saves.is_some())
            .await
            .map_err(|why| why.unwrap_or_else(|| not_a_place(save_to)))?;
        let (settings, kept, key) = self.access(project_id, save_to, &found).await?;
        let e = &found.0;
        let m = self.manifest_of(e);
        let stamp = chrono::Utc::now().format("%Y-%m-%d-%H%M%S");
        let mut saved = Vec::new();
        for (n, f) in files.iter().enumerate() {
            let name = format!("{made_by}-{stamp}-{}.{}", n + 1, extension(&f.content_type));
            let answer = self
                .armory
                .save(&m, &e.provider, &settings, key.expose(), &name, f)
                .await
                .map_err(|why| format!("saving {name} in {save_to}: {why}"));
            let answer = scrub(scrub(answer, &kept), &key)?;
            let mut one = json!({
                "path": name,
                "bytes": f.bytes.len(),
                "type": f.content_type,
                "saved_to": save_to,
            });
            if let (Some(one), Value::Object(said)) = (one.as_object_mut(), answer) {
                for (k, v) in said {
                    if k != "name" {
                        one.insert(k, v);
                    }
                }
            }
            saved.push(one);
        }
        Ok(saved)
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
                    engine_of(one).map_or(one.clone(), |e| e.name().to_string())
                ),
                _ => why,
            })?;
        let engine = match engine_of(&plain) {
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

    /// Asks the project's command judge about `case` (RFC 0066), at the
    /// address a person set, with the judge's own key, or the model
    /// provider's key its settings name, or none. The key never leaves
    /// here but to the judge.
    pub async fn judge(
        &self,
        project_id: &str,
        case: &runtime::judge::Case,
    ) -> Result<runtime::judge::Verdict, String> {
        let (judge, secret) = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            let (k, c) = connectors::connection(&**conn, project_id, connectors::JUDGE)
                .await
                .map_err(|e| e.to_string())?;
            let settings = connectors::settings_of(&**conn, project_id, connectors::JUDGE, &c)
                .await
                .map_err(|e| e.to_string())?;
            let text = |name: &str| {
                settings
                    .get(name)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            };
            let judge = runtime::judge::Judge {
                way: text("way"),
                url: text("url"),
                model: text("model"),
                thinking: text("thinking") == "on",
            };
            if judge.url.is_empty() {
                return Err("this project has no judge".into());
            }
            let secret = match text("provider_key").as_str() {
                "" => connectors::stored_secret_name(project_id, k.keys(), &c.name, "api_key"),
                provider => {
                    let (m, models) =
                        connectors::connection(&**conn, project_id, connectors::MODELS)
                            .await
                            .map_err(|e| e.to_string())?;
                    connectors::stored_secret_name(project_id, m.keys(), &models.name, provider)
                }
            };
            (judge, secret)
        };
        let key = match self.coffer.store().read(&secret).await {
            Ok(v) => Some(v),
            // A judge on the project's own machine may need none.
            Err(agent_coffer::Error::NotFound(_)) => None,
            Err(e) => return Err(e.to_string()),
        };
        let asked =
            runtime::judge::ask(&self.http, &judge, key.as_ref().map(|k| k.expose()), case).await;
        // A judge's answer goes into records people read: never the key.
        match &key {
            Some(key) => scrub(asked.map(|v| json!(v)), key).and_then(|v| {
                serde_json::from_value(v).map_err(|_| "the judge's answer".to_string())
            }),
            None => asked,
        }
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
        let (k, c) = {
            let conn = self.pool.get().await.map_err(|e| e.to_string())?;
            connectors::connection(&**conn, project_id, connection)
                .await
                .map_err(|e| e.to_string())?
        };
        let plain = c
            .secrets
            .iter()
            .find(|s| *s == secret)
            .ok_or_else(|| format!("{} has no key {secret}", c.title))?
            .as_str();
        let secret = connectors::stored_secret_name(project_id, k.keys(), &c.name, plain);
        let key = match self.coffer.store().read(&secret).await {
            Ok(v) => v,
            Err(agent_coffer::Error::NotFound(_)) => {
                return Err(format!("{}'s key is not set", c.title));
            }
            Err(e) => return Err(e.to_string()),
        };
        let outcome: Result<String, String> = match (c.name.as_str(), engine_of(plain)) {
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
            .route("/v1/store/{name}/replace", put(store_replace))
            .route("/v1/check/{project}/{connector}", post(check_connector))
            .route("/v1/perform", post(perform))
            .route("/v1/judge/{project}", post(judge))
            .route(
                "/v1/relay/{*path}",
                post(relay).layer(DefaultBodyLimit::max(runtime::broker::RELAY_BYTES)),
            )
            .route("/v1/sign-in/start", post(sign_in_start))
            .route("/v1/sign-in/finish", post(sign_in_finish))
            .route("/v1/make", post(make))
            .route("/v1/changes", post(changes))
            .route("/v1/knowledge/check", post(knowledge_check))
            .route("/v1/knowledge/scan", post(knowledge_scan))
            .route("/v1/knowledge/read", post(knowledge_read))
            .route("/v1/knowledge/write", post(knowledge_write))
            .route("/v1/knowledge/versions", post(knowledge_versions))
            .route("/v1/knowledge/move", post(knowledge_move))
            .route("/v1/knowledge/remove", post(knowledge_remove))
            .route(
                "/v1/files/add",
                post(file_add).layer(DefaultBodyLimit::max(FILE_BYTES + 1)),
            )
            .route("/v1/files/get", post(file_get))
            .route("/v1/mcp/sign-in", post(mcp_sign_in_start))
            .route("/v1/mcp/tools", post(mcp_tools))
            .route("/v1/mcp/forget", post(mcp_forget))
            .route(
                "/v1/sign-out/{project}/{connection}/{connector}",
                post(sign_out),
            )
            .with_state(self.sweeping())
    }

    /// The broker, shared, with a task that stops each run's copy of a
    /// program once its run ends (RFC 0018), until the broker is dropped.
    fn sweeping(self) -> Arc<Broker> {
        let sweep = self.places.sweep;
        let shared = Arc::new(self);
        let weak = Arc::downgrade(&shared);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let mut every = tokio::time::interval(sweep);
                loop {
                    every.tick().await;
                    let Some(b) = weak.upgrade() else { return };
                    b.sweep_programs().await;
                }
            });
        }
        shared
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

/// [`scrub`] for each of a program's values.
fn scrub_all(
    mut answer: Result<Value, String>,
    values: &std::collections::BTreeMap<String, String>,
) -> Result<Value, String> {
    for v in values.values() {
        answer = scrub(answer, &Secret::new(v.clone()));
    }
    answer
}

/// Takes any trace of a program's values out of an error's text.
fn scrub_text(why: String, values: &std::collections::BTreeMap<String, String>) -> String {
    values
        .values()
        .filter(|v| !v.is_empty())
        .fold(why, |w, v| w.replace(v.as_str(), "[key removed]"))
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

async fn sign_in_start(
    State(b): Shared,
    Json(s): Json<SignInStart>,
) -> Json<Result<SignInStarted, String>> {
    Json(b.sign_in_start(&s).await)
}

async fn sign_in_finish(
    State(b): Shared,
    Json(f): Json<SignInFinish>,
) -> Json<Result<SignedIn, String>> {
    Json(b.sign_in_finish(&f).await)
}

async fn make(State(b): Shared, Json(m): Json<Make>) -> Json<Result<Map<String, Value>, String>> {
    Json(b.make(&m).await)
}

async fn changes(State(b): Shared, Json(c): Json<ChangesSince>) -> Json<Result<Value, String>> {
    Json(b.changes(&c).await)
}

async fn knowledge_check(
    State(b): Shared,
    Json(k): Json<KnowledgePlace>,
) -> Json<Result<(), String>> {
    Json(b.knowledge_check(&k).await)
}

async fn knowledge_scan(
    State(b): Shared,
    Json(k): Json<KnowledgePlace>,
) -> Json<Result<Vec<KnownFile>, String>> {
    Json(b.knowledge_scan(&k).await)
}

async fn knowledge_read(
    State(b): Shared,
    Json(k): Json<KnowledgeRead>,
) -> Json<Result<Vec<KnowledgeText>, String>> {
    Json(b.knowledge_read(&k).await)
}

async fn knowledge_write(
    State(b): Shared,
    Json(k): Json<KnowledgeWrite>,
) -> Json<Result<KnownFile, String>> {
    Json(b.knowledge_write(&k).await)
}

async fn knowledge_versions(
    State(b): Shared,
    Json(k): Json<KnowledgeVersions>,
) -> Json<Result<Vec<KnownFile>, String>> {
    Json(b.knowledge_versions(&k).await)
}

async fn knowledge_move(
    State(b): Shared,
    Json(k): Json<KnowledgeMove>,
) -> Json<Result<KnownFile, String>> {
    Json(b.knowledge_move(&k).await)
}

async fn knowledge_remove(
    State(b): Shared,
    Json(k): Json<KnowledgeRemove>,
) -> Json<Result<(), String>> {
    Json(b.knowledge_remove(&k).await)
}

/// The earlier copies of the Markdown file `path` in `place`, newest
/// first, as `knowledge_write` keeps them: `.versions/<stem>.<time>.md`,
/// the time `YYYY-mm-dd-HHMMSS`.
async fn versions_of(place: &Place, path: &str) -> Result<Vec<KnownFile>, String> {
    use agent_fs::{Backend, Error, Rel};
    let Some(stem) = path.strip_suffix(".md") else {
        return Ok(Vec::new());
    };
    let (folder, name) = match stem.rsplit_once('/') {
        Some((f, n)) => (format!(".versions/{f}"), n),
        None => (".versions".to_string(), stem),
    };
    let entries = match place.list(&Rel::parse(&folder)?, KNOWLEDGE_FILES).await {
        Ok((entries, _)) => entries,
        Err(Error::NotFound(_)) => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let prefix = format!("{name}.");
    let mut out: Vec<KnownFile> = entries
        .into_iter()
        .filter(|e| {
            e.path
                .name()
                .and_then(|n| n.strip_prefix(&prefix))
                .and_then(|rest| rest.strip_suffix(".md"))
                .is_some_and(is_stamp)
        })
        .map(|e| KnownFile {
            path: e.path.to_string(),
            size: e.size.unwrap_or(0),
            modified: e.modified.unwrap_or(0),
        })
        .collect();
    out.sort_by(|a, b| b.path.cmp(&a.path));
    Ok(out)
}

/// A version's time as `knowledge_write` writes it: `2026-11-17-213005`.
fn is_stamp(s: &str) -> bool {
    s.len() == 17
        && s.chars().enumerate().all(|(i, c)| match i {
            4 | 7 | 10 => c == '-',
            _ => c.is_ascii_digit(),
        })
}

async fn file_add(
    State(b): Shared,
    Query(a): Query<FileAdd>,
    body: Bytes,
) -> Json<Result<KnownFile, String>> {
    Json(b.file_add(&a, &body).await)
}

/// The file's bytes, or 422 with why not.
async fn file_get(State(b): Shared, Json(g): Json<FileGet>) -> Response {
    match b.file_get(&g).await {
        Ok(bytes) => bytes.into_response(),
        Err(why) => (StatusCode::UNPROCESSABLE_ENTITY, why).into_response(),
    }
}

async fn mcp_sign_in_start(
    State(b): Shared,
    Json(s): Json<McpSignInStart>,
) -> Json<Result<SignInStarted, String>> {
    Json(b.mcp_sign_in_start(&s).await)
}

async fn mcp_tools(
    State(b): Shared,
    Json(s): Json<McpServer>,
) -> Json<Result<Vec<agent_armory::mcp::Tool>, String>> {
    Json(b.mcp_tools(&s).await)
}

async fn mcp_forget(State(b): Shared, Json(s): Json<McpServer>) -> Json<Result<(), String>> {
    Json(b.mcp_forget(&s).await)
}

async fn sign_out(
    State(b): Shared,
    UrlPath((project, connection, connector)): UrlPath<(String, String, String)>,
) -> Json<Result<(), String>> {
    Json(b.sign_out(&project, &connection, &connector).await)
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

/// Puts a key, answering whether it was not already there as it is, so
/// what gives the same key at every start records only a change.
async fn store_replace(
    State(b): Shared,
    UrlPath(name): UrlPath<String>,
    Json(key): Json<Key>,
) -> Json<Result<bool, String>> {
    let store = b.coffer.store();
    if let Ok(kept) = store.read(&name).await
        && kept.expose() == key.value
    {
        return Json(Ok(false));
    }
    let value = Secret::new(key.value);
    Json(
        store
            .put(&name, &value)
            .await
            .map(|()| true)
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

async fn judge(
    State(b): Shared,
    UrlPath(project): UrlPath<String>,
    Json(case): Json<runtime::judge::Case>,
) -> Json<Result<runtime::judge::Verdict, String>> {
    Json(b.judge(&project, &case).await)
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

/// The most files a knowledge folder holds, and the most entries in one
/// of its folders.
const KNOWLEDGE_FILES: usize = 10_000;

/// The most bytes of one knowledge file.
const KNOWLEDGE_BYTES: usize = 1 << 20;

/// Why `save_to` names no place files can be saved.
fn not_a_place(name: &str) -> String {
    format!(
        "save_to names {name}, which is not a folder connection of this project or one that takes files"
    )
}

/// Where an action's files are saved.
enum SaveTo {
    /// A folder on this machine.
    Folder(PathBuf),
    /// A signed-in connection that takes files.
    Connection,
}

/// Saves `files` into `folder`, in a folder named for the connection, each
/// under a new name, never replacing one: `fal/2026-11-06-201455-1.png`.
/// Answers each one's path, size and type.
async fn save_files(
    folder: &Path,
    save_to: &str,
    connection: &str,
    files: &[agent_armory::engine::File],
) -> Result<Vec<Value>, String> {
    use agent_fs::{Backend, Error, Local, Rel};
    let place = Local::new(folder)?;
    let dir = Rel::parse(connection)?;
    place.make_folder(&dir).await.map_err(|e| e.to_string())?;
    let stamp = chrono::Utc::now().format("%Y-%m-%d-%H%M%S");
    let mut saved = Vec::new();
    // Numbered on from the last file, past any a call in the same second
    // saved: a file paid for is never lost to a name taken.
    let mut n = 0;
    for f in files {
        let path = loop {
            n += 1;
            let path = dir.child(&format!("{stamp}-{n}.{}", extension(&f.content_type)))?;
            match place.write(&path, &f.bytes, false).await {
                Ok(()) => break path,
                Err(Error::Exists(_)) if n < 1000 => continue,
                Err(e) => return Err(format!("saving {path} in {save_to}: {e}")),
            }
        };
        saved.push(json!({
            "path": path.to_string(),
            "bytes": f.bytes.len(),
            "type": f.content_type,
            "saved_to": save_to,
        }));
    }
    Ok(saved)
}

/// A file's extension from its type: `mp3` for `audio/mpeg`.
fn extension(content_type: &str) -> &str {
    match content_type {
        "audio/mpeg" => "mp3",
        "image/jpeg" => "jpg",
        "image/svg+xml" => "svg",
        t => t
            .split_once('/')
            .map(|(_, sub)| sub)
            .filter(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric()))
            .unwrap_or("bin"),
    }
}

async fn perform(State(b): Shared, Json(p): Json<Perform>) -> Json<Result<Value, String>> {
    Json(b.perform(&p).await)
}

/// One model call of a sandbox host, from the server, which checked the
/// host's key (RFC 0062, section 4b): the key added and sent on.
async fn relay(
    State(b): Shared,
    UrlPath(path): UrlPath<String>,
    headers: axum::http::HeaderMap,
    body: Bytes,
) -> Response {
    match &b.relay {
        Some(r) => r.call(&path, &headers, body).await,
        None => crate::relay::refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "api_error",
            "the broker has no model key for sandbox hosts: set FELLA_RELAY_MODEL_KEY on fella-broker",
        ),
    }
}

/// Listens on `socket`. Its directory is made, or set, readable and
/// writable by its user only, before the socket is made in it, so no
/// other user can open the socket even for a moment. A socket left by a
/// broker that stopped is replaced.
pub fn bind(socket: &Path) -> Result<UnixListener, String> {
    let dir = socket
        .parent()
        .ok_or_else(|| format!("{}: a socket needs a directory", socket.display()))?;
    let bad = |e: std::io::Error| format!("{}: {e}", dir.display());
    // Only a folder made here is closed to others: one that was there, such
    // as /tmp, may be shared.
    if !dir.exists() {
        std::fs::create_dir_all(dir).map_err(bad)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(bad)?;
    }
    let mode = std::fs::metadata(dir).map_err(bad)?.permissions().mode();
    if mode & 0o077 != 0 {
        return Err(format!(
            "{} is open to other users: give the broker's socket a folder only you may open (chmod 700)",
            dir.display()
        ));
    }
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
        ]
        .map(String::from);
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

    #[tokio::test]
    async fn files_are_saved_in_the_folder_under_new_names() {
        let folder = std::env::temp_dir().join(format!("saved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = |t: &str, b: &[u8]| agent_armory::engine::File {
            content_type: t.into(),
            bytes: b.to_vec(),
        };
        let files = [file("image/png", b"one"), file("image/png", b"two!")];
        let saved = save_files(&folder, "media", "fal", &files).await.unwrap();
        assert_eq!(saved.len(), 2);
        for (s, f) in saved.iter().zip(&files) {
            let path = s["path"].as_str().unwrap();
            assert!(path.starts_with("fal/") && path.ends_with(".png"), "{s}");
            assert_eq!(s["bytes"], f.bytes.len());
            assert_eq!(s["saved_to"], "media");
            assert_eq!(std::fs::read(folder.join(path)).unwrap(), f.bytes);
        }
        let again = save_files(&folder, "media", "fal", &files).await.unwrap();
        assert!(
            again.iter().all(|a| !saved.contains(a)),
            "new names, nothing replaced"
        );
        assert!(
            save_files(&folder, "media", "../out", &files)
                .await
                .is_err()
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_files_type_gives_its_extension() {
        assert_eq!(extension("audio/mpeg"), "mp3");
        assert_eq!(extension("image/jpeg"), "jpg");
        assert_eq!(extension("image/png"), "png");
        assert_eq!(extension("image/x.weird+thing"), "bin");
        assert_eq!(extension("nonsense"), "bin");
    }
}
