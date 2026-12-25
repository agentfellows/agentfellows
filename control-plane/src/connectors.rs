//! Connectors (RFC 0002): the outside services agents act on, each
//! described by a manifest written here once, as data: the keys it needs,
//! the hosts it reaches, its actions with their schemas, which of them
//! read text from outside or need a person's approval, and how often a
//! project may call them.
//!
//! A project adds an action to its catalog by name, as a tool of kind
//! `connector`; the tool's description, schema and `outside` come from the
//! manifest, and the project may make it need approval, never the
//! opposite (`agents::add_tool`). When a run of an agent given such a tool
//! starts, the run gets an agent-coffer grant for each key the tool needs,
//! holder `run:<id>`; grants are revoked once the run has ended, however
//! it ended. The broker, the only program that reads keys, redeems the
//! grant when the gateway asks it to do the action.
//!
//! A project sets a connector up as one or more **connections** (RFC 0009),
//! each with a name, its own keys and its own settings. The first is named
//! as the connector and always exists; others are added by a person. A
//! connection's actions are tools named `<connection>.<verb>`.
//!
//! An application may call an action itself, with its API key ([`call`],
//! RFC 0009), for work no agent does: only an action a person allowed for
//! applications on that connection ([`set_application_actions`]), on a
//! grant of one minute to the key, revoked when the call ends. One that
//! needs a person's approval is never called, only proposed ([`propose`],
//! RFC 0027), and done when a person approves. [`dry_run`] checks a call
//! as a real one is checked and does nothing.
//!
//! Keys are the project's own: a key's name in the store is the project's
//! id, the connection's name and the manifest's name ([`secret_name`]).

use std::time::Duration;

use agent_coffer::{Coffer, GrantRequest, MAX_TTL};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::agents::Tool;
use crate::audit::{self, Actor, Entry};
use crate::broker::{self, Perform};
use crate::secrets::Sealed;

/// The program that reads keys, named in refusals.
pub const BROKER: &str = "fella-broker";

/// How long an approved proposal's grant lasts: long enough to do the one
/// action.
pub const PROPOSAL_GRANT: Duration = Duration::from_secs(5 * 60);

/// A connector's manifest.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Connector {
    pub name: String,
    pub title: String,
    /// What kind of service it is, as its manifest says, such as
    /// `documents`: how an application groups its actions. Empty when it
    /// says none.
    pub category: String,
    /// The keys it takes, by the manifest's names.
    pub secrets: Vec<String>,
    /// Any one of the keys is enough, and the first the project has set is
    /// used: one engine or another. Otherwise it needs every one.
    pub one_key: bool,
    /// What it needs that is not a secret, such as an account's handle.
    pub settings: Vec<Setting>,
    /// The hosts the broker reaches for it.
    pub hosts: Vec<String>,
    /// The hosts whose addresses an agent may be told after a person
    /// approves one of its outside actions (RFC 0073); none unless the
    /// manifest says.
    pub fact_hosts: Vec<String>,
    pub actions: Vec<Action>,
    pub limits: Limits,
}

/// One setting a connector takes from the project.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Setting {
    pub name: String,
    pub description: String,
    pub required: bool,
    /// What it is when the project has not set it.
    pub default: Option<String>,
    /// It says where the connection's key is sent, such as a server's
    /// address, so only a person may set it: a key with the scope could
    /// otherwise point the key at a server of its own.
    pub sends_key: bool,
    /// It keeps actions to a place, such as Google Drive's folder, so only
    /// a person may change it.
    pub guards: bool,
}

/// One action of a connector: a tool a project may add.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Action {
    pub name: String,
    /// What it does, in words for people.
    pub about: String,
    /// What it does, in words for the model.
    pub description: String,
    pub input_schema: Value,
    /// Its answers are text from strangers.
    pub outside: bool,
    /// A call waits for a person's approval, whatever the project says.
    pub needs_approval: bool,
    /// It uses the connector's key; one that does not, such as reading a
    /// public page, needs no grant.
    pub uses_key: bool,
    /// What it can do (RFC 0013): read, write, or destructive, which no
    /// project uses until a person adds it to the catalog.
    pub level: Level,
    /// It reaches people outside the project and cannot be taken back
    /// (RFC 0057).
    pub public: bool,
}

pub use agent_armory::Level;

/// How many calls of a connector's actions a project may make that ran,
/// in the last minute and the last day.
#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Limits {
    pub per_minute: i64,
    pub per_day: i64,
}

/// Every built-in connector: each of agent-armory's catalogue, in its
/// order (the web, Bluesky, GitHub, Google Drive, ElevenLabs, fal.ai...),
/// so a connector added there is one here, and the model providers.
pub fn all() -> Vec<Connector> {
    let mut all: Vec<Connector> = agent_armory::catalog::all()
        .iter()
        .map(|e| from_catalog(&e.manifest.connector.name))
        .collect();
    all.push(models());
    all.push(judge());
    all.push(bucket());
    all
}

/// The web: searching it through a model provider's own search or Brave's,
/// and reading a public page. Native: the broker's own code runs it.
#[cfg(test)]
fn web() -> Connector {
    from_catalog("web")
}

#[cfg(test)]
mod catalog_guard {
    /// The web's manifest offers the freshness the search code accepts.
    #[test]
    fn the_webs_file_and_its_code_agree() {
        let web = super::web();
        let search = web.actions.iter().find(|a| a.name == "web.search").unwrap();
        assert_eq!(
            search.input_schema["properties"]["freshness"]["enum"],
            serde_json::json!(crate::web::FRESHNESS)
        );
    }
}

/// A connector written as data (RFC 0013), from agent-armory's catalogue.
/// The catalogue's connectors are made once and kept.
fn from_catalog(name: &str) -> Connector {
    use std::sync::OnceLock;
    static MADE: OnceLock<Vec<Connector>> = OnceLock::new();
    MADE.get_or_init(|| {
        agent_armory::catalog::all()
            .iter()
            .map(|e| from_manifest(&e.manifest))
            .collect()
    })
    .iter()
    .find(|c| c.name == name)
    .expect("a connector in the catalogue")
    .clone()
}

/// A connector as its manifest says: one of the catalogue's, or a
/// project's own (RFC 0070).
pub fn from_manifest(m: &agent_armory::Manifest) -> Connector {
    let c = &m.connector;
    Connector {
        name: c.name.clone(),
        title: c.title.clone(),
        category: c.category.clone().unwrap_or_default(),
        secrets: c.secrets.clone(),
        one_key: c.one_key,
        settings: m
            .settings
            .iter()
            .map(|s| Setting {
                name: s.name.clone(),
                description: s.description.clone(),
                required: s.required,
                default: s.default.clone(),
                sends_key: s.sends_key,
                guards: s.guards,
            })
            .collect(),
        hosts: c.hosts.clone(),
        fact_hosts: c.fact_hosts.clone(),
        actions: m
            .actions
            .iter()
            .map(|a| Action {
                name: format!("{}.{}", c.name, a.name),
                about: a.about.clone(),
                description: a.description.clone(),
                input_schema: a.input.clone(),
                outside: a.outside,
                needs_approval: a.ask_first,
                uses_key: a.uses_key,
                level: a.level,
                public: a.public,
            })
            .collect(),
        limits: Limits {
            per_minute: c.limits.per_minute,
            per_day: c.limits.per_day,
        },
    }
}

/// The name of the connector (and its connection) that keeps the project's
/// model providers' keys.
pub const MODELS: &str = "models";

/// Model providers: the keys a project's agent services call their
/// providers with. It has no actions. A key is put and checked like any
/// connector's, and handed by `fella-broker run` to the one program that
/// needs it, never through the socket.
fn models() -> Connector {
    Connector {
        name: MODELS.into(),
        title: "Model providers".into(),
        category: "models".into(),
        secrets: ["anthropic_api_key", "deepseek_api_key", "openai_api_key"]
            .map(String::from)
            .to_vec(),
        // A project uses the providers it has; no one is needed.
        one_key: true,
        settings: Vec::new(),
        hosts: Vec::new(),
        fact_hosts: Vec::new(),
        actions: Vec::new(),
        limits: Limits {
            per_minute: 0,
            per_day: 0,
        },
    }
}

/// The name of the connector (and its connection) that says where the
/// project's command judge is (RFC 0066).
pub const JUDGE: &str = "judge";

/// The keys of the model providers a judge may use in place of a key of its
/// own: a model the project's agents already use.
pub const JUDGE_PROVIDER_KEYS: &[&str] =
    &["anthropic_api_key", "openai_api_key", "deepseek_api_key"];

/// The command judge (RFC 0066, section 4): where the broker asks about a
/// command the project's rules leave to a judge, with its key when it has
/// one. It has no actions: no agent may be given it as a tool; the server
/// asks it through the broker. A project has a judge once a person sets
/// its `url`; every setting is a person's, since each says where a key or a
/// command goes.
fn judge() -> Connector {
    let setting = |name: &str, description: &str, required| Setting {
        name: name.into(),
        description: description.into(),
        required,
        default: None,
        sends_key: true,
        guards: false,
    };
    Connector {
        name: JUDGE.into(),
        title: "Command judge".into(),
        category: "judge".into(),
        secrets: vec!["api_key".into()],
        // A judge on the project's own machine needs no key.
        one_key: true,
        settings: vec![
            setting(
                "way",
                "How it is reached: openai (chat completions, as Ollama, llama.cpp and vLLM serve), anthropic, or api (a judge API of the project's own).",
                true,
            ),
            setting(
                "url",
                "Its address, such as http://127.0.0.1:11434/v1 for Ollama.",
                true,
            ),
            setting("model", "The model, for openai and anthropic.", false),
            Setting {
                name: "thinking".into(),
                description: "Whether the model may think before it answers: off, unless set to on. Off asks an openai judge for reasoning_effort none, and asks again without it if the judge refuses the field.".into(),
                required: false,
                default: Some("off".into()),
                sends_key: false,
                guards: false,
            },
            setting(
                "provider_key",
                "A model provider's key of the project to use in place of a key of its own: anthropic_api_key, openai_api_key or deepseek_api_key.",
                false,
            ),
        ],
        hosts: Vec::new(),
        fact_hosts: Vec::new(),
        actions: Vec::new(),
        limits: Limits {
            per_minute: 0,
            per_day: 0,
        },
    }
}

/// The name of the connector of a bucket a project keeps its files in
/// (RFC 0072).
pub const BUCKET: &str = "bucket";

/// A bucket of S3 or a store that speaks its API, such as Cloudflare R2
/// (RFC 0072): where a project's files are kept when it is chosen as their
/// place. It has no actions, so no agent is ever given it; the broker
/// reads and writes it with agent-fs. Every setting is a person's, since
/// each says where the key is sent or what it reaches. A project may add
/// several, each a connection of its own.
fn bucket() -> Connector {
    let setting = |name: &str, description: &str, required, default: Option<&str>| Setting {
        name: name.into(),
        description: description.into(),
        required,
        default: default.map(String::from),
        sends_key: true,
        guards: false,
    };
    Connector {
        name: BUCKET.into(),
        title: "Bucket".into(),
        category: "storage".into(),
        secrets: vec!["access_key_id".into(), "secret_access_key".into()],
        one_key: false,
        settings: vec![
            setting(
                "endpoint",
                "The store's address, such as https://<account>.r2.cloudflarestorage.com or https://s3.eu-central-1.amazonaws.com.",
                true,
                None,
            ),
            setting("bucket", "The bucket's name.", true, None),
            setting(
                "prefix",
                "The folder inside the bucket the files are kept in, such as agentfellows/desk; none for the whole bucket.",
                false,
                None,
            ),
            setting(
                "region",
                "The bucket's region, such as eu-central-1; auto for Cloudflare R2.",
                false,
                Some("auto"),
            ),
        ],
        hosts: Vec::new(),
        fact_hosts: Vec::new(),
        actions: Vec::new(),
        limits: Limits {
            per_minute: 0,
            per_day: 0,
        },
    }
}

/// GitHub's API, unless the project's repository is on an Enterprise server.
pub const DEFAULT_GITHUB_API: &str = "https://api.github.com";

/// The connector named `name`.
pub fn find(name: &str) -> Result<Connector, Error> {
    all()
        .into_iter()
        .find(|c| c.name == name)
        .ok_or_else(|| Error::NotFound(format!("connector {name}")))
}

/// The connector named `name` in a project: the catalogue's, or the
/// project's own with an approved version (RFC 0070).
pub async fn find_in<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Connector, Error> {
    if let Ok(k) = find(name) {
        return Ok(k);
    }
    match crate::project_connectors::in_use(c, project_id, name).await? {
        Some((m, _)) => Ok(from_manifest(&m)),
        None => Err(Error::NotFound(format!("connector {name}"))),
    }
}

/// The connector an action belongs to, and the action.
pub fn action(name: &str) -> Option<(Connector, Action)> {
    all().into_iter().find_map(|c| {
        let a = c.actions.iter().find(|a| a.name == name)?.clone();
        Some((c, a))
    })
}

/// A connector set up in a project under a name (RFC 0009). The first
/// connection of a connector is named as it and always exists; the rest
/// are added by a person.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Connection {
    pub name: String,
    pub connector: String,
    /// The connection whose keys this one uses, of the same connector, such
    /// as a second Drive folder signed in with the first's sign-in (RFC
    /// 0017); `None` when its keys are its own.
    pub keys_from: Option<String>,
}

impl Connection {
    /// A connector's own connection, which always exists.
    fn own(connector: &str) -> Connection {
        Connection {
            name: connector.into(),
            connector: connector.into(),
            keys_from: None,
        }
    }

    /// The connection its keys are kept under: the one it uses the keys
    /// of, or its own.
    pub fn keys(&self) -> &str {
        self.keys_from.as_deref().unwrap_or(&self.name)
    }
}

/// Whether `name` can name a connection: lower-case letters, digits and
/// underscores, starting with a letter, 2 to 40 characters.
pub fn valid_connection_name(name: &str) -> bool {
    (2..=40).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// A connection with its connector's manifest and one of its actions.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub connection: String,
    /// The connection its keys are kept under ([`Connection::keys`]).
    pub keys: String,
    pub connector: Connector,
    /// The manifest's action: its name is the connector's, such as
    /// `bluesky.post`, whatever the connection is called.
    pub action: Action,
}

/// Whether `tool` opens a web address the agent names.
pub async fn opens_address<C: GenericClient>(
    c: &C,
    project_id: &str,
    tool: &str,
) -> Result<bool, Error> {
    let found = resolve(c, project_id, tool).await?;
    Ok(found.is_some_and(|r| r.action.name == "web.fetch"))
}

/// The hosts whose addresses an agent may be told after a person approves
/// a call of `tool` (RFC 0073): its connector's, or its MCP server's. None
/// for a tool of neither.
pub async fn fact_hosts<C: GenericClient>(
    c: &C,
    project_id: &str,
    tool: &str,
) -> Result<Vec<String>, Error> {
    if let Some(r) = resolve(c, project_id, tool).await? {
        return Ok(r.connector.fact_hosts);
    }
    Ok(crate::mcp::resolve(c, project_id, tool)
        .await?
        .map(|m| m.server.fact_hosts)
        .unwrap_or_default())
}

/// The tool an action is, on a connection: `founder_bluesky.post`.
pub fn tool_name(connection: &str, action: &Action) -> String {
    let verb = action
        .name
        .split_once('.')
        .map_or(action.name.as_str(), |(_, v)| v);
    format!("{connection}.{verb}")
}

/// Every connection of a project: one for each built-in connector, named
/// as it, one for each of the project's own approved connectors, then the
/// ones a person added, by name.
pub async fn connections<C: GenericClient>(
    c: &C,
    project_id: &str,
) -> Result<Vec<Connection>, Error> {
    let mut out: Vec<Connection> = all()
        .into_iter()
        .map(|k| Connection::own(&k.name))
        .collect();
    for name in crate::project_connectors::approved_names(c, project_id).await? {
        out.push(Connection::own(&name));
    }
    let rows = c
        .query(
            "SELECT name, connector, keys_from FROM agent_runtime.connections
             WHERE project_id::text = $1 ORDER BY created_at, name",
            &[&project_id],
        )
        .await?;
    out.extend(rows.iter().map(|r| Connection {
        name: r.get(0),
        connector: r.get(1),
        keys_from: r.get(2),
    }));
    Ok(out)
}

/// The connection `name` and its connector's manifest.
pub async fn connection<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<(Connection, Connector), Error> {
    if let Ok(k) = find(name) {
        return Ok((Connection::own(&k.name), k));
    }
    if let Some((m, _)) = crate::project_connectors::in_use(c, project_id, name).await? {
        return Ok((Connection::own(name), from_manifest(&m)));
    }
    let row = c
        .query_opt(
            "SELECT connector, keys_from FROM agent_runtime.connections
             WHERE project_id::text = $1 AND name = $2",
            &[&project_id, &name],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("a connection {name}")))?;
    let connector: String = row.get(0);
    let k = find_in(c, project_id, &connector).await?;
    Ok((
        Connection {
            name: name.into(),
            connector,
            keys_from: row.get(1),
        },
        k,
    ))
}

/// Adds a connection of `connector` called `name`, recorded as
/// `connection.added`. A connector's own name is its first connection's,
/// which exists already.
///
/// With `keys_from`, it uses that connection's keys: one of the same
/// connector whose keys are its own. Its settings and tools stay its own.
pub async fn add_connection(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    connector: &str,
    name: &str,
    keys_from: Option<&str>,
) -> Result<Connection, Error> {
    let k = find_in(tx, project_id, connector).await?;
    if !valid_connection_name(name) {
        return Err(Error::Invalid(
            "a connection's name is 2 to 40 lower-case letters, digits and underscores, starting with a letter"
                .into(),
        ));
    }
    crate::keys::project(tx, project_id).await?;
    // A connector's own name is its first connection's, so no other
    // connection may take it, nor an MCP server's.
    if all().iter().any(|c| c.name == name)
        || crate::mcp::server(tx, project_id, name).await.is_ok()
        || crate::project_connectors::version(tx, project_id, name, None)
            .await
            .is_ok()
    {
        return Err(Error::Exists(format!("a connection {name}")));
    }
    if let Some(from) = keys_from {
        let (lender, _) = match connection(tx, project_id, from).await {
            Ok(found) => found,
            Err(Error::NotFound(_)) => {
                return Err(Error::Invalid(format!(
                    "{name} would use the keys of {from}, which is not a connection"
                )));
            }
            Err(e) => return Err(e),
        };
        if lender.connector != k.name {
            return Err(Error::Invalid(format!(
                "{from} is a {} connection, not {}: a connection uses the keys of its own connector's",
                lender.connector, k.title
            )));
        }
        if let Some(further) = &lender.keys_from {
            return Err(Error::Invalid(format!(
                "{from} uses the keys of {further}: use {further}'s"
            )));
        }
    }
    let added = tx
        .execute(
            "INSERT INTO agent_runtime.connections (project_id, name, connector, keys_from)
             VALUES ($1::text::uuid, $2, $3, $4) ON CONFLICT DO NOTHING",
            &[&project_id, &name, &k.name, &keys_from],
        )
        .await?;
    if added == 0 {
        return Err(Error::Exists(format!("a connection {name}")));
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "connection.added".into(),
            target_kind: "connection".into(),
            target_id: name.into(),
            data: audit::data(&json!({ "connector": k.name, "keys_from": keys_from })),
        },
    )
    .await?;
    Ok(Connection {
        name: name.into(),
        connector: k.name,
        keys_from: keys_from.map(String::from),
    })
}

/// The connections that use the keys of `name`, by name.
pub async fn borrowers<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Vec<String>, Error> {
    let rows = c
        .query(
            "SELECT name FROM agent_runtime.connections
             WHERE project_id::text = $1 AND keys_from = $2 ORDER BY name",
            &[&project_id, &name],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// What a connection leaves behind when it goes: its settings, its
/// allowed actions and its tools. Shared with a project's own connector,
/// whose own connection goes with it.
pub(crate) async fn forget_connection(
    tx: &Transaction<'_>,
    project_id: &str,
    name: &str,
) -> Result<(), Error> {
    tx.execute(
        "DELETE FROM agent_runtime.connector_settings WHERE project_id::text = $1 AND connector = $2",
        &[&project_id, &name],
    )
    .await?;
    // Emptied, not deleted: the server role may update this row, and a
    // connection added again under the name starts with no allowed action.
    tx.execute(
        "UPDATE agent_runtime.connection_application_actions SET actions = '{}', updated_at = now()
         WHERE project_id::text = $1 AND connection = $2",
        &[&project_id, &name],
    )
    .await?;
    tx.execute(
        "DELETE FROM agent_runtime.tools
         WHERE project_id::text = $1 AND kind = 'connector' AND name LIKE $2",
        &[&project_id, &format!("{name}.%")],
    )
    .await?;
    Ok(())
}

/// Removes an added connection with its settings and its tools in the
/// catalog, recorded as `connection.removed`. Its keys are the broker's
/// to remove. The first connection of a connector cannot be removed: its
/// keys can.
pub async fn remove_connection(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
) -> Result<(), Error> {
    if find(name).is_ok() {
        return Err(Error::Invalid(format!(
            "{name} is the connector's own connection and stays; remove its keys instead"
        )));
    }
    let using = borrowers(tx, project_id, name).await?;
    if !using.is_empty() {
        return Err(Error::Invalid(format!(
            "{} use the keys of {name}: remove them first",
            using.join(", ")
        )));
    }
    let gone = tx
        .execute(
            "DELETE FROM agent_runtime.connections WHERE project_id::text = $1 AND name = $2",
            &[&project_id, &name],
        )
        .await?;
    if gone == 0 {
        return Err(Error::NotFound(format!("a connection {name}")));
    }
    forget_connection(tx, project_id, name).await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "connection.removed".into(),
            target_kind: "connection".into(),
            target_id: name.into(),
            data: audit::data(&json!({})),
        },
    )
    .await?;
    Ok(())
}

/// The tool `tool` names, if it is an action of one of the project's
/// connections: `founder_bluesky.post` is `bluesky.post` on the
/// connection `founder_bluesky`.
pub async fn resolve<C: GenericClient>(
    c: &C,
    project_id: &str,
    tool: &str,
) -> Result<Option<Resolved>, Error> {
    let Some((name, verb)) = tool.split_once('.') else {
        return Ok(None);
    };
    let (conn, connector) = match connection(c, project_id, name).await {
        Ok(found) => found,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let wanted = format!("{}.{verb}", connector.name);
    let Some(action) = connector.actions.iter().find(|a| a.name == wanted).cloned() else {
        return Ok(None);
    };
    Ok(Some(Resolved {
        keys: conn.keys().to_string(),
        connection: conn.name,
        connector,
        action,
    }))
}

/// A tool a connection gives, whether a connector's action or one of an
/// MCP server's tools (RFC 0013 step 4), as the catalog and the broker's
/// grants need it.
#[derive(Clone, Debug)]
pub struct Described {
    pub connection: String,
    /// What the model is told it does.
    pub description: String,
    pub input_schema: Value,
    pub outside: bool,
    pub needs_approval: bool,
    pub uses_key: bool,
    pub level: Level,
    /// The keys a call borrows, by their names in the store.
    pub secrets: Vec<String>,
}

/// The connection's tool `tool` in a project: a connector's action, or an
/// MCP server's tool.
pub async fn described<C: GenericClient>(
    c: &C,
    project_id: &str,
    tool: &str,
) -> Result<Option<Described>, Error> {
    if let Some(r) = resolve(c, project_id, tool).await? {
        let description = if r.connection == r.connector.name {
            r.action.description.to_string()
        } else {
            format!(
                "{} This is the project's {} connection.",
                r.action.description, r.connection
            )
        };
        return Ok(Some(Described {
            secrets: r
                .connector
                .secrets
                .iter()
                .map(|s| stored_secret_name(project_id, &r.keys, &r.connector.name, s))
                .collect(),
            connection: r.connection,
            description,
            input_schema: r.action.input_schema,
            outside: r.action.outside,
            needs_approval: r.action.needs_approval,
            uses_key: r.action.uses_key,
            level: r.action.level,
        }));
    }
    Ok(crate::mcp::resolve(c, project_id, tool).await?.map(|m| {
        let schema = if m.tool.input_schema["type"] == "object" {
            m.tool.input_schema
        } else {
            json!({ "type": "object" })
        };
        Described {
            description: format!(
                "{} (A tool of the project's {} MCP server.)",
                m.tool.description.trim(),
                m.server.title
            ),
            // A program's keys are its environment's; a server's, its
            // sign-in's tokens or its headers' values.
            secrets: match &m.program {
                Some(p) => std::iter::once(crate::mcp::PROGRAM.to_string())
                    .chain(p.env.iter().map(|v| crate::mcp::Program::secret(v)))
                    .map(|secret| crate::mcp::secret_name(project_id, &m.server.name, &secret))
                    .collect(),
                None => m
                    .server
                    .secrets()
                    .iter()
                    .map(|secret| crate::mcp::secret_name(project_id, &m.server.name, secret))
                    .collect(),
            },
            connection: m.server.name,
            input_schema: schema,
            // A server's answers are a stranger's words.
            outside: true,
            needs_approval: false,
            uses_key: true,
            level: m.tool.level,
        }
    }))
}

/// A connection's settings in a project, each one the project set or its
/// default; one with neither is left out.
pub async fn settings_of<C: GenericClient>(
    c: &C,
    project_id: &str,
    connection: &str,
    connector: &Connector,
) -> Result<Map<String, Value>, Error> {
    // The table's `connector` column holds the connection's name: a
    // connector's own for the first, which is what it held before
    // connections.
    let stored: Option<Value> = c
        .query_opt(
            "SELECT settings FROM agent_runtime.connector_settings
             WHERE project_id::text = $1 AND connector = $2",
            &[&project_id, &connection],
        )
        .await?
        .map(|r| r.get(0));
    let stored = stored.unwrap_or_default();
    let mut out = Map::new();
    for s in &connector.settings {
        match stored.get(&s.name).and_then(Value::as_str) {
            Some(v) => {
                out.insert(s.name.clone(), json!(v));
            }
            None => {
                if let Some(d) = &s.default {
                    out.insert(s.name.clone(), json!(d));
                }
            }
        }
    }
    Ok(out)
}

/// Replaces a connection's settings in a project, each a string the
/// manifest names, the required ones present. Recorded as
/// `connector.settings_set`, with the settings: none is a secret.
pub async fn set_settings(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    connection: &str,
    connector: &Connector,
    settings: &Map<String, Value>,
) -> Result<Map<String, Value>, Error> {
    let mut problems = Vec::new();
    for (name, value) in settings {
        if !connector.settings.iter().any(|s| &s.name == name) {
            problems.push(format!("{} takes no setting {name}", connector.title));
        }
        match value.as_str() {
            Some(v) if !v.trim().is_empty() && v.len() <= 500 => {}
            _ => problems.push(format!("{name} is a string of 1 to 500 characters")),
        }
    }
    if let Some(Value::String(api)) = settings.get("api")
        && !(api.starts_with("https://") || api.starts_with("http://"))
    {
        problems.push("api is an address starting with https://".to_string());
    }
    if let Some(Value::String(repo)) = settings.get("repo")
        && connector.name == "github"
        && parse_repo(repo).is_none()
    {
        problems.push("repo is owner/name, such as agentfellows/desk".to_string());
    }
    if connector.name == BUCKET {
        problems.extend(bucket_problems(settings));
    }
    // A judge's settings left empty are no judge: what a rule leaves to
    // one goes to a person (RFC 0066).
    let no_judge = connector.name == JUDGE && settings.is_empty();
    if connector.name == JUDGE && !no_judge {
        problems.extend(judge_problems(settings));
    }
    for s in connector
        .settings
        .iter()
        .filter(|s| s.required && !no_judge)
    {
        if !settings.contains_key(&s.name) {
            problems.push(format!(
                "{} needs {}: {}",
                connector.title, s.name, s.description
            ));
        }
    }
    if !problems.is_empty() {
        return Err(Error::Invalid(problems.join("; ")));
    }
    crate::keys::project(tx, project_id).await?;
    let stored = Value::Object(settings.clone());
    tx.execute(
        "INSERT INTO agent_runtime.connector_settings (project_id, connector, settings)
         VALUES ($1::text::uuid, $2, $3)
         ON CONFLICT (project_id, connector) DO UPDATE SET settings = EXCLUDED.settings,
             updated_at = now()",
        &[&project_id, &connection, &stored],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "connector.settings_set".into(),
            target_kind: "connector".into(),
            target_id: connection.into(),
            data: audit::data(&stored),
        },
    )
    .await?;
    settings_of(tx, project_id, connection, connector).await
}

/// What is wrong with a bucket's settings: an address that is not https,
/// but for this machine, or that has a path, and a name that is not a
/// bucket's. agent-fs checks them again before any request.
fn bucket_problems(settings: &Map<String, Value>) -> Vec<String> {
    let text = |name: &str| settings.get(name).and_then(Value::as_str).unwrap_or("");
    let mut problems = Vec::new();
    let endpoint = text("endpoint");
    let local = ["http://127.0.0.1", "http://localhost", "http://[::1]"]
        .iter()
        .any(|l| endpoint.starts_with(l));
    if !endpoint.is_empty() {
        let rest = endpoint
            .strip_prefix("https://")
            .or_else(|| local.then(|| endpoint.split_once("://").map_or("", |(_, r)| r)));
        match rest {
            None => problems.push("endpoint is an address starting with https://".to_string()),
            Some(r) if r.trim_end_matches('/').contains('/') || r.contains('?') => problems.push(
                "endpoint is the store's address alone, such as https://<account>.r2.cloudflarestorage.com: the bucket is its own setting".to_string(),
            ),
            Some(_) => {}
        }
    }
    let bucket = text("bucket");
    let named = (3..=63).contains(&bucket.len())
        && bucket
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-' || c == b'.');
    if !bucket.is_empty() && !named {
        problems.push(
            "bucket is a bucket's name: 3 to 63 lower-case letters, digits, dots and hyphens"
                .to_string(),
        );
    }
    let prefix = text("prefix");
    if prefix.starts_with('/') || prefix.split('/').any(|p| p == ".." || p == ".") {
        problems
            .push("prefix is a folder inside the bucket, such as agentfellows/desk".to_string());
    }
    problems
}

/// What is wrong with a judge's settings: its way, its address, a model
/// for a model, and the provider key it names.
fn judge_problems(settings: &Map<String, Value>) -> Vec<String> {
    let text = |name: &str| settings.get(name).and_then(Value::as_str).unwrap_or("");
    let mut problems = Vec::new();
    let way = text("way");
    if !crate::judge::WAYS.contains(&way) {
        problems.push("way is openai, anthropic or api".to_string());
    }
    let url = text("url");
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        problems.push("url is an address starting with https:// or http://".to_string());
    }
    if way != "api" && text("model").is_empty() {
        problems.push(format!("a judge reached as {way} needs a model"));
    }
    if !["", "off", "on"].contains(&text("thinking")) {
        problems.push("thinking is off or on".to_string());
    }
    let key = text("provider_key");
    if !key.is_empty() && !JUDGE_PROVIDER_KEYS.contains(&key) {
        problems.push(format!(
            "provider_key is one of {}",
            JUDGE_PROVIDER_KEYS.join(", ")
        ));
    }
    problems
}

/// A repository's owner and name from `owner/name`: letters, digits, `.`,
/// `-` and `_`, as GitHub names them.
pub fn parse_repo(repo: &str) -> Option<(&str, &str)> {
    let (owner, name) = repo.split_once('/')?;
    let plain = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    };
    (plain(owner) && plain(name)).then_some((owner, name))
}

/// Whose registered app a provider's sign-in uses (RFC 0013): the
/// project's own, set by a person, or else the application's, which the
/// software built on this server ships and gives it at start.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppSource {
    Own,
    Application,
}

impl AppSource {
    /// In the order a sign-in looks for them: the project's own first.
    pub const ALL: [AppSource; 2] = [AppSource::Own, AppSource::Application];

    pub fn as_str(self) -> &'static str {
        match self {
            AppSource::Own => "own",
            AppSource::Application => "application",
        }
    }

    pub fn parse(s: &str) -> Option<AppSource> {
        AppSource::ALL.into_iter().find(|a| a.as_str() == s)
    }
}

/// A provider's sign-in app's name in the store. A connection's name has
/// no hyphen, so no key of a connection is ever named this.
pub fn sign_in_app_name(project_id: &str, provider: &str, source: AppSource) -> String {
    format!("{project_id}-sign-in-app-{provider}-{}", source.as_str())
}

/// A project's key's name in the store: its id, the connection's name and
/// the manifest's name, so one server's projects never share a key, nor
/// do two connections of one project.
pub fn secret_name(project_id: &str, connection: &str, secret: &str) -> String {
    format!("{project_id}-{connection}-{secret}")
}

/// The connection whose name a key is stored under. A model provider's
/// key is the project's one copy wherever another connector takes it too,
/// such as `deepseek_api_key` for web search: it is kept under the
/// `models` connection and set once. Any other key is kept under its own
/// connection.
pub fn key_connection<'a>(connection: &'a str, connector: &str, secret: &str) -> &'a str {
    if connector != MODELS && models().secrets.iter().any(|s| s == secret) {
        MODELS
    } else {
        connection
    }
}

/// A key's name in the store, for a connection of `connector`: see
/// [`key_connection`].
pub fn stored_secret_name(
    project_id: &str,
    connection: &str,
    connector: &str,
    secret: &str,
) -> String {
    secret_name(
        project_id,
        key_connection(connection, connector, secret),
        secret,
    )
}

/// A key's name before connections (RFC 0009): the project's id and the
/// manifest's name. The broker renames these once.
pub fn legacy_secret_name(project_id: &str, secret: &str) -> String {
    format!("{project_id}-{secret}")
}

/// How long the grant for one application call lasts: one minute.
pub const CALL_GRANT: Duration = Duration::from_secs(60);

/// The actions of `connection` that the project's applications may call,
/// by the manifest's names such as `github.issues`; none until a person
/// allows some.
pub async fn application_actions<C: GenericClient>(
    c: &C,
    project_id: &str,
    connection: &str,
) -> Result<Vec<String>, Error> {
    let row = c
        .query_opt(
            "SELECT actions FROM agent_runtime.connection_application_actions
             WHERE project_id::text = $1 AND connection = $2",
            &[&project_id, &connection],
        )
        .await?;
    Ok(row.map(|r| r.get(0)).unwrap_or_default())
}

/// Replaces the actions of `connection` that applications may call,
/// recorded as `connection.application_actions_set` with the list. Each is
/// one of the connector's, by the manifest's name, and none may need
/// approval: an application can only propose those ([`propose`]), and they
/// are never run without a person.
pub async fn set_application_actions(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    connection: &str,
    connector: &Connector,
    actions: &[String],
) -> Result<Vec<String>, Error> {
    let mut problems = Vec::new();
    for name in actions {
        if !connector.actions.iter().any(|a| &a.name == name) {
            problems.push(format!("{} has no action {name}", connector.title));
        }
    }
    if !problems.is_empty() {
        return Err(Error::Invalid(problems.join("; ")));
    }
    let mut list: Vec<String> = actions.to_vec();
    list.sort();
    list.dedup();
    crate::keys::project(tx, project_id).await?;
    tx.execute(
        "INSERT INTO agent_runtime.connection_application_actions (project_id, connection, actions)
         VALUES ($1::text::uuid, $2, $3)
         ON CONFLICT (project_id, connection) DO UPDATE SET actions = EXCLUDED.actions,
             updated_at = now()",
        &[&project_id, &connection, &list],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "connection.application_actions_set".into(),
            target_kind: "connection".into(),
            target_id: connection.into(),
            data: audit::data(&json!({ "actions": list })),
        },
    )
    .await?;
    Ok(list)
}

/// Why an application's call did not happen or did not succeed.
#[derive(Debug)]
pub enum CallError {
    /// Refused before anything ran: an action the connector lacks, one not
    /// allowed for applications, or input that does not fit.
    Refused(Error),
    /// Past the connection's limits; the text says when to try again.
    OverLimit(String),
    /// The broker or the service failed it. The text holds no key.
    Failed(String),
}

impl From<Error> for CallError {
    fn from(e: Error) -> CallError {
        CallError::Refused(e)
    }
}

/// An application's call, checked and ready: the action exists, a person
/// allowed it for applications, the input fits its schema, and the
/// connection is within its limits.
struct Checked {
    connection: String,
    connector: Connector,
    settings: Map<String, Value>,
    action: Action,
    tool: String,
    input: Value,
}

/// Checks a call of `action` on `connection` as every way of making one
/// is checked. An action that needs approval is refused unless `propose`,
/// which only asks a person.
async fn check_call(
    pool: &Pool,
    project_id: &str,
    connection: &str,
    action: &str,
    input: Value,
    propose: bool,
) -> Result<Checked, CallError> {
    let (conn_name, connector, settings, allowed) = {
        let conn = pool.get().await.map_err(Error::from)?;
        let (k, connector) = self::connection(&**conn, project_id, connection).await?;
        let settings = settings_of(&**conn, project_id, &k.name, &connector).await?;
        let allowed = application_actions(&**conn, project_id, &k.name).await?;
        (k.name, connector, settings, allowed)
    };
    // The manifest's name, or the connection's own name for the tool.
    let verb = action.split_once('.').map_or(action, |(_, v)| v);
    let wanted = format!("{}.{verb}", connector.name);
    let Some(manifest) = connector.actions.iter().find(|a| a.name == wanted) else {
        return Err(Error::NotFound(format!("{} has no action {action}", conn_name)).into());
    };
    if manifest.needs_approval && !propose {
        return Err(Error::Forbidden(format!(
            "{} needs a person's approval: propose it with \"propose\": true",
            manifest.name
        ))
        .into());
    }
    if !allowed.contains(&manifest.name.to_string()) {
        return Err(Error::Forbidden(format!(
            "{} is not allowed for applications on {conn_name}; a signed-in person allows it",
            manifest.name
        ))
        .into());
    }
    let input = if input.is_null() { json!({}) } else { input };
    crate::gateway::conforms(&manifest.input_schema, &input).map_err(|why| {
        Error::Invalid(format!(
            "the input does not fit {}'s schema: {why}",
            manifest.name
        ))
    })?;
    let tool = tool_name(&conn_name, manifest);
    {
        let conn = pool.get().await.map_err(Error::from)?;
        if let Some(why) = over_limits(&**conn, project_id, &tool).await? {
            return Err(CallError::OverLimit(why));
        }
        // The project's own day's limit on the connection (RFC 0016).
        if let Some(o) = crate::upkeep::over(&**conn, project_id, None, &conn_name).await? {
            return Err(CallError::OverLimit(o.why(&connector.title)));
        }
    }
    let action = manifest.clone();
    Ok(Checked {
        connection: conn_name,
        connector,
        settings,
        action,
        tool,
        input,
    })
}

/// What a dry run of a call would do, in one sentence.
fn would(c: &Checked, propose: bool) -> String {
    let level = match c.action.level {
        Level::Read => "read",
        Level::Write => "write",
        Level::Destructive => "destructive",
    };
    if propose {
        format!(
            "It would ask a person to approve \"{}\" ({}) on the {} connection, a {level} action, \
             and do it once they approve; nothing was proposed and no key was used.",
            c.action.about, c.action.name, c.connection
        )
    } else {
        format!(
            "It would do \"{}\" ({}) on the {} connection now, a {level} action, with this input; \
             nothing was done and no key was used.",
            c.action.about, c.action.name, c.connection
        )
    }
}

/// A call checked in full and not made (RFC 0027): the same checks as
/// [`call`], or as [`propose`] when `propose` is set, then no grant, no
/// request to the service and no proposal. Answers what it would do.
/// Recorded as `connector.dry_run` with the action, never the input; it is
/// not `connector.called`, so it does not count against the limits.
pub async fn dry_run(
    pool: &Pool,
    actor: &Actor,
    project_id: &str,
    connection: &str,
    action: &str,
    input: Value,
    propose: bool,
) -> Result<Value, CallError> {
    let c = check_call(pool, project_id, connection, action, input, propose).await?;
    let mut conn = pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "connector.dry_run".into(),
            target_kind: "connection".into(),
            target_id: c.connection.clone(),
            data: audit::data(&json!({ "action": c.action.name, "request_approval": propose })),
        },
    )
    .await
    .map_err(CallError::from)?;
    tx.commit().await.map_err(Error::from)?;
    Ok(json!({
        "dry_run": true,
        "action": c.action.name,
        "input": c.input,
        "level": c.action.level,
        "would": would(&c, propose),
    }))
}

/// An application proposes a call (RFC 0027): checked as a call is, then
/// kept as a proposal for a person to decide, with no run and no agent and
/// the key as its proposer. It is allowed for any action a person allowed
/// for applications, one that needs approval included; nothing is done
/// until a person approves it, and then the server does it as it does an
/// approved agent's proposal. The application reads the outcome from the
/// proposal.
pub async fn propose(
    pool: &Pool,
    actor: &Actor,
    project_id: &str,
    connection: &str,
    action: &str,
    input: Value,
) -> Result<crate::proposals::Proposal, CallError> {
    let c = check_call(pool, project_id, connection, action, input, true).await?;
    let mut conn = pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    let made =
        crate::proposals::create_for_application(&tx, actor, project_id, &c.tool, &c.input).await?;
    tx.commit().await.map_err(Error::from)?;
    Ok(made)
}

/// One call of an action by an application (RFC 0009): `actor` is its API
/// key. The action is the manifest's name (`github.issues`), or the
/// connection's tool name for it. The key's holder gets a grant for the
/// action's keys for one minute, the broker does the action, and the
/// grants are revoked however it went. Recorded as `connector.called`
/// with how it went, never the input or the answer.
pub async fn call(
    pool: &Pool,
    broker: &broker::Client,
    actor: &Actor,
    project_id: &str,
    connection: &str,
    action: &str,
    input: Value,
) -> Result<Value, CallError> {
    let Checked {
        connection: conn_name,
        connector,
        settings,
        action: manifest,
        tool,
        input,
    } = check_call(pool, project_id, connection, action, input, false).await?;
    let holder = format!("{}:{}", actor.kind, actor.id);
    let grants = if manifest.uses_key {
        grant(pool, project_id, &holder, &tool, CALL_GRANT).await?
    } else {
        Vec::new()
    };
    let done = broker
        .perform(&Perform {
            project_id: project_id.to_string(),
            holder: holder.clone(),
            tool,
            arguments: input,
            settings,
        })
        .await;
    // Revoked whether it worked or not; only these grants, so a call made
    // at the same time by the same key keeps its own.
    let coffer = coffer(pool);
    for id in &grants {
        coffer
            .revoke(id, "the call ended")
            .await
            .map_err(coffer_error)?;
    }
    let mut conn = pool.get().await.map_err(Error::from)?;
    let tx = conn.transaction().await.map_err(Error::from)?;
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "connector.called".into(),
            target_kind: "connection".into(),
            target_id: conn_name.clone(),
            data: audit::data(&json!({ "action": manifest.name, "ok": done.is_ok() })),
        },
    )
    .await
    .map_err(CallError::from)?;
    tx.commit().await.map_err(Error::from)?;
    crate::upkeep::after_call(pool, project_id, &conn_name, &connector.title, &done)
        .await
        .map_err(CallError::from)?;
    done.map_err(CallError::Failed)
}

/// Who holds a run's grants.
pub fn run_holder(run_id: &str) -> String {
    format!("run:{run_id}")
}

/// Who holds an approved proposal's grant.
pub fn proposal_holder(proposal_id: &str) -> String {
    format!("proposal:{proposal_id}")
}

/// The grants are made and revoked in the database; nothing here reads a
/// key, so the store is sealed.
fn coffer(pool: &Pool) -> Coffer<Sealed> {
    Coffer::new(Sealed::new(BROKER), pool.clone())
}

/// Grants `holder` each key `tool` needs, through that tool, for `ttl`.
async fn grant(
    pool: &Pool,
    project_id: &str,
    holder: &str,
    tool: &str,
    ttl: Duration,
) -> Result<Vec<String>, Error> {
    let found = {
        let conn = pool.get().await?;
        described(&**conn, project_id, tool).await?
    };
    let Some(found) = found else {
        return Err(Error::Invalid(format!("{tool} is not a connector action")));
    };
    let coffer = coffer(pool);
    let mut ids = Vec::new();
    for name in found.secrets {
        let made = coffer
            .grant(&GrantRequest {
                secret: &name,
                holder,
                tool,
                purpose: holder,
                ttl,
            })
            .await
            .map_err(coffer_error)?;
        ids.push(made.id);
    }
    Ok(ids)
}

/// Grants a starting run the keys of its connector tools, for its time
/// limit and at most agent-coffer's longest, an hour.
pub async fn grant_run(
    pool: &Pool,
    project_id: &str,
    run_id: &str,
    run_minutes: i32,
    tools: &[Tool],
) -> Result<(), Error> {
    let ttl = Duration::from_secs(60 * run_minutes.max(1) as u64).min(MAX_TTL);
    let holder = run_holder(run_id);
    for t in tools.iter().filter(|t| t.kind == "connector") {
        let uses_key = {
            let conn = pool.get().await?;
            described(&**conn, project_id, &t.name)
                .await?
                .is_some_and(|d| d.uses_key)
        };
        if uses_key {
            grant(pool, project_id, &holder, &t.name, ttl).await?;
        }
    }
    Ok(())
}

/// Grants an approved proposal the keys of its one action, for
/// [`PROPOSAL_GRANT`].
pub async fn grant_proposal(
    pool: &Pool,
    project_id: &str,
    proposal_id: &str,
    tool: &str,
) -> Result<(), Error> {
    let holder = proposal_holder(proposal_id);
    grant(pool, project_id, &holder, tool, PROPOSAL_GRANT)
        .await
        .map(|_| ())
}

/// Revokes every live grant of `holder`.
pub async fn revoke(pool: &Pool, holder: &str, reason: &str) -> Result<u64, Error> {
    coffer(pool)
        .revoke_holder(holder, reason)
        .await
        .map_err(coffer_error)
}

/// Revokes the live grants of every run that has ended, however it ended:
/// its session, a person, a key, a guardrail or the kill switch. The
/// gateway refuses an ended run's calls already; this leaves it nothing
/// the broker would redeem either. Answers how many were revoked.
pub async fn revoke_ended(pool: &Pool) -> Result<u64, Error> {
    let holders: Vec<String> = {
        let conn = pool.get().await?;
        conn.query(
            "SELECT DISTINCT g.holder FROM agent_coffer.grants g
             JOIN agent_runtime.runs r ON g.holder = 'run:' || r.id::text
             WHERE r.status = 'ended' AND g.revoked_at IS NULL AND g.expires_at > now()",
            &[],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect()
    };
    let mut revoked = 0;
    for holder in holders {
        revoked += revoke(pool, &holder, "the run ended").await?;
    }
    Ok(revoked)
}

/// Why a call of `tool` would go past its connection's limits, or `None`
/// when it is within them. Calls that ran are counted, from the project's
/// tool call history.
pub async fn over_limits<C: GenericClient>(
    c: &C,
    project_id: &str,
    tool: &str,
) -> Result<Option<String>, Error> {
    let Some(Resolved {
        connection,
        connector,
        ..
    }) = resolve(c, project_id, tool).await?
    else {
        return Ok(None);
    };
    // Every action of the connection counts, whoever called it.
    let names: Vec<String> = connector
        .actions
        .iter()
        .map(|a| tool_name(&connection, a))
        .collect();
    // Agents' calls that ran, and the application's: each is recorded as
    // `connector.called` in the audit chain, so the limits are shared.
    let row = c
        .query_one(
            "SELECT
                 (SELECT count(*) FROM agent_runtime.tool_calls
                  WHERE project_id::text = $1 AND tool = ANY($2) AND refused_by IS NULL
                    AND created_at > now() - interval '1 minute')
               + (SELECT count(*) FROM agent_runtime.audit_events
                  WHERE company_id::text = $1 AND action = 'connector.called' AND target_id = $3
                    AND occurred_at > now() - interval '1 minute'),
                 (SELECT count(*) FROM agent_runtime.tool_calls
                  WHERE project_id::text = $1 AND tool = ANY($2) AND refused_by IS NULL
                    AND created_at > now() - interval '1 day')
               + (SELECT count(*) FROM agent_runtime.audit_events
                  WHERE company_id::text = $1 AND action = 'connector.called' AND target_id = $3
                    AND occurred_at > now() - interval '1 day')",
            &[&project_id, &names, &connection],
        )
        .await?;
    let (minute, day): (i64, i64) = (row.get(0), row.get(1));
    let l = connector.limits;
    Ok(if minute >= l.per_minute {
        Some(format!(
            "{} allows {} calls a minute; try again shortly",
            connector.title, l.per_minute
        ))
    } else if day >= l.per_day {
        Some(format!(
            "{} allows {} calls a day; try again tomorrow",
            connector.title, l.per_day
        ))
    } else {
        None
    })
}

/// agent-coffer's error as the crate's, without a value: it never holds
/// one.
fn coffer_error(e: agent_coffer::Error) -> Error {
    match e {
        agent_coffer::Error::Database(e) => Error::Database(e),
        other => Error::Invalid(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_manifest_is_well_formed() {
        for c in all() {
            assert!(!c.secrets.is_empty(), "{}", c.name);
            for a in &c.actions {
                assert!(a.name.starts_with(&format!("{}.", c.name)), "{}", a.name);
                assert_eq!(a.input_schema["type"], "object", "{}", a.name);
                assert_eq!(action(&a.name).unwrap().0.name, c.name);
            }
            for s in &c.secrets {
                let name = stored_secret_name(
                    "0196f6a2-0000-7000-8000-000000000001",
                    &"x".repeat(40),
                    &c.name,
                    s,
                );
                assert!(agent_coffer::valid_name(&name), "{name}");
            }
        }
        assert!(action("web.nothing").is_none());
        assert!(find("web").is_ok());
    }

    /// RFC 0057: an action that reaches people changes something, and the
    /// catalog's posts and emails say so.
    #[test]
    fn a_public_action_is_one_that_changes() {
        for c in all() {
            for a in c.actions.iter().filter(|a| a.public) {
                assert_ne!(a.level, Level::Read, "{}", a.name);
            }
        }
        for name in ["bluesky.post", "gmail.send", "github.comment"] {
            assert!(action(name).unwrap().1.public, "{name}");
        }
        assert!(!action("google_drive.create_doc").unwrap().1.public);
    }

    #[test]
    fn connection_names_are_checked() {
        for ok in ["bluesky", "founder_bluesky", "b2", "ab"] {
            assert!(valid_connection_name(ok), "{ok}");
        }
        for bad in [
            "",
            "a",
            "Bluesky",
            "2fa",
            "founder-bluesky",
            "has.dot",
            &"a".repeat(41),
        ] {
            assert!(!valid_connection_name(bad), "{bad}");
        }
    }

    #[test]
    fn a_providers_key_is_kept_once() {
        // Web search's DeepSeek key is the models connection's.
        assert_eq!(key_connection("web", "web", "deepseek_api_key"), "models");
        assert_eq!(
            key_connection("web_two", "web", "deepseek_api_key"),
            "models"
        );
        assert_eq!(
            key_connection("models", "models", "deepseek_api_key"),
            "models"
        );
        // Any other key is its own connection's.
        assert_eq!(key_connection("web", "web", "brave_search_api_key"), "web");
        assert_eq!(
            stored_secret_name("p1", "founder_bluesky", "bluesky", "bluesky_app_password"),
            "p1-founder_bluesky-bluesky_app_password"
        );
        assert_eq!(
            stored_secret_name("p1", "web", "web", "deepseek_api_key"),
            "p1-models-deepseek_api_key"
        );
    }

    #[test]
    fn a_repository_is_owner_slash_name() {
        assert_eq!(parse_repo("desk/work"), Some(("desk", "work")));
        assert_eq!(parse_repo("a.b-c/d_e"), Some(("a.b-c", "d_e")));
        for bad in [
            "",
            "desk",
            "desk/",
            "/work",
            "a/b/c",
            "de sk/work",
            "desk/wo?rk",
        ] {
            assert_eq!(parse_repo(bad), None, "{bad}");
        }
    }

    #[test]
    fn only_the_settings_that_send_a_key_are_a_persons() {
        let every = all();
        let sends: Vec<(&str, &str)> = every
            .iter()
            .flat_map(|c| {
                c.settings
                    .iter()
                    .map(move |s| (c.name.as_str(), s.name.as_str(), s.sends_key))
            })
            .filter(|(_, _, sends)| *sends)
            .map(|(c, s, _)| (c, s))
            .collect();
        assert_eq!(
            sends,
            [
                ("bluesky", "pds"),
                ("github", "api"),
                ("linear", "api"),
                ("notion", "api"),
                ("slack", "api"),
                ("asana", "api"),
                ("hubspot", "api"),
                ("intercom", "api"),
                ("sentry", "api"),
                ("sendgrid", "api"),
                // Each says where commands, or a key, go.
                ("judge", "way"),
                ("judge", "url"),
                ("judge", "model"),
                ("judge", "provider_key"),
                ("bucket", "endpoint"),
                ("bucket", "bucket"),
                ("bucket", "prefix"),
                ("bucket", "region")
            ]
        );
    }

    #[test]
    fn a_tool_is_named_by_its_connection() {
        let (_, post) = action("bluesky.post").unwrap();
        assert_eq!(tool_name("founder_bluesky", &post), "founder_bluesky.post");
        assert_eq!(tool_name("bluesky", &post), "bluesky.post");
    }
}
