//! MCP servers as connections (RFC 0013 step 4): a server a person adds by
//! its address, signed in to on its own page, whose tools become the
//! connection's actions under the names agents are given them by, such as
//! `linear.create_issue`.
//!
//! Each tool starts off: a person switches it on by adding it to the tool
//! catalog, as a connector's action is, and one that deletes only with a
//! person's session. The tools the server last listed are kept here; when
//! it lists them again and a tool's description has changed, the tool
//! leaves the catalog, so a server never changes what an agent is told
//! without a person reading it again. The broker keeps the server's
//! client registration and the sign-in's tokens.

use serde::Serialize;
use serde_json::{Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::connectors::{self, Level};

/// The key the sign-in's tokens are stored under, after the connection.
pub const TOKENS: &str = "mcp_tokens";

/// The key a program's server has in place of a sign-in (RFC 0018): a
/// random value the program never sees, so a call of its tools needs a
/// live grant as every connection's does.
pub const PROGRAM: &str = "mcp_program";

/// The key the server's client registration is stored under.
pub const CLIENT: &str = "mcp_client";

/// How a remote server is signed in to (RFC 0071): MCP's OAuth, or keys
/// a person gives in headers.
pub const OAUTH: &str = "oauth";
pub const HEADER: &str = "header";

/// The most headers a server's keys go in.
const MAX_HEADERS: usize = 8;

/// The most fact hosts a server has.
const MAX_FACT_HOSTS: usize = 20;

/// The key a header's value is stored under, after the connection, such
/// as `header_x-api-key`: header names are the same in any case.
pub fn header_secret(header: &str) -> String {
    format!("header_{}", header.to_ascii_lowercase())
}

/// An MCP server a project added.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Server {
    /// The connection's name: its tools are `<name>.<verb>`.
    pub name: String,
    pub url: String,
    pub title: String,
    /// What kind of service it is, such as `work`, as a connector's
    /// category says.
    pub category: String,
    /// The name its sign-in page shows the application by.
    pub client_name: String,
    /// How it is signed in to: [`OAUTH`] or [`HEADER`].
    pub sign_in: String,
    /// For [`HEADER`], the names of the headers that carry its keys.
    pub headers: Vec<String>,
    /// The hosts whose addresses an agent may be told after a person
    /// approves a call of this server's tools (RFC 0073). A remote server
    /// starts with its own host, a program with none.
    pub fact_hosts: Vec<String>,
}

impl Server {
    /// The names its keys are stored under, after the connection: a
    /// header's value each, or the sign-in's tokens.
    pub fn secrets(&self) -> Vec<String> {
        if self.sign_in == HEADER {
            self.headers.iter().map(|h| header_secret(h)).collect()
        } else {
            vec![TOKENS.to_string()]
        }
    }
}

/// One of a server's tools, as it last listed it.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct McpTool {
    /// The name agents are given it by: `<server>.<verb>`.
    pub name: String,
    /// The server's own name for it.
    pub tool: String,
    pub title: Option<String>,
    pub description: String,
    pub input_schema: Value,
    pub level: Level,
}

/// A tool of a project's MCP server, found by its name.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub server: Server,
    pub tool: McpTool,
    /// When the server is a program on this machine (RFC 0018).
    pub program: Option<Program>,
}

/// An MCP server that is a program on this machine (RFC 0018), as a person
/// added it: the values of its environment are keys, kept by the broker,
/// so only their names are here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct Program {
    /// The command and its arguments.
    pub command: Vec<String>,
    /// The names of its environment variables, such as `GITHUB_TOKEN`.
    #[serde(default)]
    pub env: Vec<String>,
    /// Folders it may read.
    #[serde(default)]
    pub read: Vec<String>,
    /// Folders it may read and change.
    #[serde(default)]
    pub change: Vec<String>,
    /// Whether it may reach the internet; off unless a person says.
    #[serde(default)]
    pub network: bool,
}

impl Program {
    /// The program as agent-armory runs it, with `values` for its
    /// environment.
    pub fn with_values(
        &self,
        values: std::collections::BTreeMap<String, String>,
    ) -> agent_armory::program::Program {
        agent_armory::program::Program {
            command: self.command.clone(),
            env: values,
            read: self.read.iter().map(Into::into).collect(),
            change: self.change.iter().map(Into::into).collect(),
            network: self.network,
        }
    }

    /// The key an environment variable's value is stored under, after the
    /// connection, such as `env_GITHUB_TOKEN`.
    pub fn secret(variable: &str) -> String {
        format!("env_{variable}")
    }
}

/// The address a program's server is recorded with, as it has none.
pub fn program_url(name: &str) -> String {
    format!("program:{name}")
}

/// The name of a server's key in the store.
pub fn secret_name(project_id: &str, server: &str, secret: &str) -> String {
    connectors::secret_name(project_id, server, secret)
}

/// The verb a server's tool is given by: lower-case letters, digits and
/// `_`, starting with a letter, at most 48 characters.
pub fn verb_of(tool: &str) -> String {
    let mut v: String = tool
        .chars()
        .map(|c| {
            let c = c.to_ascii_lowercase();
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '_'
            }
        })
        .collect();
    if !v.starts_with(|c: char| c.is_ascii_lowercase()) {
        v.insert_str(0, "t_");
    }
    v.truncate(48);
    v
}

const SERVER_COLUMNS: &str =
    "name, url, title, category, client_name, sign_in, headers, fact_hosts";

fn server_of(r: &tokio_postgres::Row) -> Server {
    Server {
        name: r.get(0),
        url: r.get(1),
        title: r.get(2),
        category: r.get(3),
        client_name: r.get(4),
        sign_in: r.get(5),
        headers: r.get(6),
        fact_hosts: r.get(7),
    }
}

/// The host of a remote server's address, which its fact hosts start as:
/// its answers most often link to its own pages. A program has none.
pub fn own_host(url: &str) -> Vec<String> {
    reqwest::Url::parse(url)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .into_iter()
        .collect()
}

/// Whether `host` is a host an address may be on: lower-case letters,
/// digits, `.` and `-`, such as `github.com`, with no scheme or path.
fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
}

/// Sets the hosts whose addresses an agent may be told after an approval
/// (RFC 0073), recorded as `mcp.fact_hosts_set` with the hosts. They are a
/// setting that says where data may go, so the route that calls this is a
/// person's alone (RFC 0009). Answers the server as it now is.
pub async fn set_fact_hosts(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    hosts: &[String],
) -> Result<Server, Error> {
    if hosts.len() > MAX_FACT_HOSTS {
        return Err(Error::Invalid(format!(
            "an MCP server has at most {MAX_FACT_HOSTS} fact hosts"
        )));
    }
    if let Some(bad) = hosts.iter().find(|h| !valid_host(h)) {
        return Err(Error::Invalid(format!(
            "{bad:?} is not a host: lower-case letters, digits, . and -, such as github.com"
        )));
    }
    // Once each, in the order given.
    let mut kept: Vec<String> = Vec::new();
    for h in hosts {
        if !kept.contains(h) {
            kept.push(h.clone());
        }
    }
    let changed = tx
        .execute(
            "UPDATE agent_runtime.mcp_servers SET fact_hosts = $3
             WHERE project_id::text = $1 AND name = $2",
            &[&project_id, &name, &kept],
        )
        .await?;
    if changed == 0 {
        return Err(Error::NotFound(format!("an MCP server {name}")));
    }
    record(
        tx,
        actor,
        project_id,
        "mcp.fact_hosts_set",
        name,
        json!({ "fact_hosts": kept }),
    )
    .await?;
    server(tx, project_id, name).await
}

/// Adds the MCP server at `url` as the connection `name`, recorded as
/// `mcp.added`. No connection or connector may have the name already.
pub async fn add(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    s: &Server,
) -> Result<Server, Error> {
    if !connectors::valid_connection_name(&s.name) {
        return Err(Error::Invalid(
            "a connection's name is 2 to 40 lower-case letters, digits and underscores, starting with a letter"
                .into(),
        ));
    }
    if !s.url.starts_with("https://")
        && !s.url.starts_with("http://")
        && s.url != program_url(&s.name)
    {
        return Err(Error::Invalid(
            "an MCP server's url is an http or https address".into(),
        ));
    }
    if s.title.trim().is_empty() || s.client_name.trim().is_empty() {
        return Err(Error::Invalid(
            "an MCP server has a title and a client_name".into(),
        ));
    }
    match s.sign_in.as_str() {
        OAUTH if s.headers.is_empty() => {}
        OAUTH => {
            return Err(Error::Invalid(
                "headers are for a server signed in with keys: sign_in header".into(),
            ));
        }
        HEADER => {
            if s.headers.is_empty() || s.headers.len() > MAX_HEADERS {
                return Err(Error::Invalid(format!(
                    "a server signed in with keys names 1 to {MAX_HEADERS} headers"
                )));
            }
            let mut seen = std::collections::BTreeSet::new();
            for h in &s.headers {
                agent_armory::mcp::check_header_name(h).map_err(Error::Invalid)?;
                if !seen.insert(h.to_ascii_lowercase()) {
                    return Err(Error::Invalid(format!("the header {h} is named twice")));
                }
            }
        }
        other => {
            return Err(Error::Invalid(format!(
                "{other:?} is not a sign-in an MCP server is added with: oauth or header"
            )));
        }
    }
    if !s.category.is_empty() && !connectors::valid_connection_name(&s.category) {
        return Err(Error::Invalid(
            "a category is lower-case letters, digits and _".into(),
        ));
    }
    crate::keys::project(tx, project_id).await?;
    let taken = connectors::connections(tx, project_id)
        .await?
        .into_iter()
        .find(|c| c.name == s.name);
    if let Some(c) = taken {
        return Err(Error::Exists(name_taken(&s.name, &c.connector)));
    }
    let fact_hosts = own_host(&s.url);
    let added = tx
        .execute(
            "INSERT INTO agent_runtime.mcp_servers
               (project_id, name, url, title, category, client_name, sign_in, headers, fact_hosts)
             VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9) ON CONFLICT DO NOTHING",
            &[
                &project_id,
                &s.name,
                &s.url,
                &s.title,
                &s.category,
                &s.client_name,
                &s.sign_in,
                &s.headers,
                &fact_hosts,
            ],
        )
        .await?;
    if added == 0 {
        return Err(Error::Exists(format!(
            "an MCP server named {}: give this one another name",
            s.name
        )));
    }
    record(
        tx,
        actor,
        project_id,
        "mcp.added",
        &s.name,
        json!({ "url": s.url, "sign_in": s.sign_in, "headers": s.headers,
                "fact_hosts": fact_hosts }),
    )
    .await?;
    Ok(Server {
        fact_hosts,
        ..s.clone()
    })
}

/// Adds a program on this machine as the MCP server `name` (RFC 0018),
/// recorded as `mcp.program_added` with its command, folders, network and
/// the names of its environment, never their values. Refused when the
/// program could not be run as given, such as a package without an exact
/// version.
pub async fn add_program(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    title: &str,
    category: &str,
    p: &Program,
) -> Result<Server, Error> {
    let values = p.env.iter().map(|n| (n.clone(), String::new())).collect();
    agent_armory::program::check(&p.with_values(values)).map_err(Error::Invalid)?;
    let server = add(
        tx,
        actor,
        project_id,
        &Server {
            name: name.into(),
            url: program_url(name),
            title: title.trim().into(),
            category: category.into(),
            client_name: title.trim().into(),
            // A program has no sign-in; its keys are its environment's.
            sign_in: OAUTH.into(),
            headers: Vec::new(),
            fact_hosts: Vec::new(),
        },
    )
    .await?;
    tx.execute(
        "INSERT INTO agent_runtime.mcp_programs (project_id, server, command, env, read, change, network)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7)",
        &[
            &project_id,
            &name,
            &json!(p.command),
            &p.env,
            &p.read,
            &p.change,
            &p.network,
        ],
    )
    .await?;
    record(
        tx,
        actor,
        project_id,
        "mcp.program_added",
        name,
        json!({ "command": p.command, "env": p.env, "read": p.read,
                "change": p.change, "network": p.network }),
    )
    .await?;
    Ok(server)
}

/// The program MCP server `name` is, or `None` for a server at an address.
pub async fn program<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Option<Program>, Error> {
    let row = c
        .query_opt(
            "SELECT command, env, read, change, network FROM agent_runtime.mcp_programs
             WHERE project_id::text = $1 AND server = $2",
            &[&project_id, &name],
        )
        .await?;
    Ok(row.map(|r| {
        let command: Value = r.get(0);
        Program {
            command: serde_json::from_value(command).unwrap_or_default(),
            env: r.get(1),
            read: r.get(2),
            change: r.get(3),
            network: r.get(4),
        }
    }))
}

/// The project's MCP servers, by when they were added.
pub async fn servers<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Server>, Error> {
    Ok(c.query(
        &format!(
            "SELECT {SERVER_COLUMNS} FROM agent_runtime.mcp_servers
                 WHERE project_id::text = $1 ORDER BY created_at, name"
        ),
        &[&project_id],
    )
    .await?
    .iter()
    .map(server_of)
    .collect())
}

/// The project's MCP server `name`.
pub async fn server<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Server, Error> {
    c.query_opt(
        &format!(
            "SELECT {SERVER_COLUMNS} FROM agent_runtime.mcp_servers
             WHERE project_id::text = $1 AND name = $2"
        ),
        &[&project_id, &name],
    )
    .await?
    .map(|r| server_of(&r))
    .ok_or_else(|| Error::NotFound(format!("an MCP server {name}")))
}

/// The tools server `name` last listed, by name.
pub async fn tools<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Vec<McpTool>, Error> {
    let rows = c
        .query(
            "SELECT verb, tool, title, description, input_schema, level FROM agent_runtime.mcp_tools
             WHERE project_id::text = $1 AND server = $2 ORDER BY verb",
            &[&project_id, &name],
        )
        .await?;
    Ok(rows.iter().map(|r| tool_of(name, r)).collect())
}

/// Says which connection holds a name an MCP server asked for, and offers
/// another, so a person who never opened the Connections page knows why
/// `github` is refused: the built-in GitHub connector holds it.
fn name_taken(name: &str, connector: &str) -> String {
    let title = connectors::all()
        .into_iter()
        .find(|c| c.name == connector)
        .map(|c| c.title)
        .unwrap_or_else(|| connector.to_string());
    format!(
        "{name} as a name: the {title} connection on the Connections page has it, so give this server another, such as {name}_mcp"
    )
}

fn tool_of(server: &str, r: &tokio_postgres::Row) -> McpTool {
    let verb: String = r.get(0);
    let level: String = r.get(5);
    McpTool {
        name: format!("{server}.{verb}"),
        tool: r.get(1),
        title: r.get(2),
        description: r.get(3),
        input_schema: r.get(4),
        level: match level.as_str() {
            "read" => Level::Read,
            "write" => Level::Write,
            _ => Level::Destructive,
        },
    }
}

fn level_str(l: Level) -> &'static str {
    match l {
        Level::Read => "read",
        Level::Write => "write",
        Level::Destructive => "destructive",
    }
}

/// Keeps the tools the server just listed, recorded as `mcp.listed`. A
/// tool whose description or schema changed, or that the server no longer
/// lists, leaves the catalog if it was there: the names that did are
/// answered, and recorded.
pub async fn listed(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    listed: &[agent_armory::mcp::Tool],
) -> Result<Vec<String>, Error> {
    let before = tools(tx, project_id, name).await?;
    let mut now: Vec<(String, &agent_armory::mcp::Tool)> = Vec::new();
    for t in listed {
        let mut verb = verb_of(&t.name);
        let mut n = 2;
        while now.iter().any(|(v, _)| *v == verb) {
            verb = format!("{}_{n}", verb_of(&t.name));
            n += 1;
        }
        now.push((verb, t));
    }
    let mut off = Vec::new();
    for b in &before {
        let verb = b.name.split_once('.').map_or("", |(_, v)| v);
        let same = now.iter().any(|(v, t)| {
            v == verb
                && t.name == b.tool
                && t.description == b.description
                && t.input_schema == b.input_schema
                && t.level == b.level
        });
        if !same {
            let removed = tx
                .execute(
                    "DELETE FROM agent_runtime.tools WHERE project_id::text = $1 AND name = $2",
                    &[&project_id, &b.name],
                )
                .await?;
            if removed > 0 {
                off.push(b.name.clone());
            }
        }
    }
    tx.execute(
        "DELETE FROM agent_runtime.mcp_tools WHERE project_id::text = $1 AND server = $2",
        &[&project_id, &name],
    )
    .await?;
    for (verb, t) in &now {
        tx.execute(
            "INSERT INTO agent_runtime.mcp_tools
               (project_id, server, verb, tool, title, description, input_schema, level)
             VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8)",
            &[
                &project_id,
                &name,
                verb,
                &t.name,
                &t.title,
                &t.description,
                &t.input_schema,
                &level_str(t.level),
            ],
        )
        .await?;
    }
    record(
        tx,
        actor,
        project_id,
        "mcp.listed",
        name,
        json!({ "tools": now.len(), "switched_off": off }),
    )
    .await?;
    Ok(off)
}

/// The project's MCP tool `name`, such as `linear.create_issue`.
pub async fn resolve<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Option<Resolved>, Error> {
    let Some((server_name, verb)) = name.split_once('.') else {
        return Ok(None);
    };
    let server = match server(c, project_id, server_name).await {
        Ok(s) => s,
        Err(Error::NotFound(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let row = c
        .query_opt(
            "SELECT verb, tool, title, description, input_schema, level FROM agent_runtime.mcp_tools
             WHERE project_id::text = $1 AND server = $2 AND verb = $3",
            &[&project_id, &server_name, &verb],
        )
        .await?;
    let Some(r) = row else { return Ok(None) };
    Ok(Some(Resolved {
        tool: tool_of(server_name, &r),
        program: program(c, project_id, server_name).await?,
        server,
    }))
}

/// Records that a person gave the value of a server's `header`, as
/// `mcp.secret_set`, with the header's name alone. The header must be one
/// the server was added with; its name as added is answered.
pub async fn secret_set(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    header: &str,
) -> Result<String, Error> {
    let s = server(tx, project_id, name).await?;
    let found = s
        .headers
        .iter()
        .find(|h| h.eq_ignore_ascii_case(header))
        .filter(|_| s.sign_in == HEADER)
        .cloned()
        .ok_or_else(|| Error::NotFound(format!("a header {header} of the MCP server {name}")))?;
    record(
        tx,
        actor,
        project_id,
        "mcp.secret_set",
        name,
        json!({ "header": found }),
    )
    .await?;
    Ok(found)
}

/// Removes an MCP server, its tools and theirs in the catalog, recorded as
/// `mcp.removed`. Its keys are the broker's to remove.
pub async fn remove(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
) -> Result<(), Error> {
    server(tx, project_id, name).await?;
    tx.execute(
        "DELETE FROM agent_runtime.tools WHERE project_id::text = $1 AND name LIKE $2",
        &[&project_id, &format!("{name}.%")],
    )
    .await?;
    tx.execute(
        "DELETE FROM agent_runtime.mcp_servers WHERE project_id::text = $1 AND name = $2",
        &[&project_id, &name],
    )
    .await?;
    record(tx, actor, project_id, "mcp.removed", name, json!({})).await
}

async fn record(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    action: &str,
    name: &str,
    data: Value,
) -> Result<(), Error> {
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: action.into(),
            target_kind: "connection".into(),
            target_id: name.into(),
            data: audit::data(&data),
        },
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_says_what_holds_it() {
        let said = name_taken("github", "github");
        assert!(said.contains("the GitHub connection"), "{said}");
        assert!(said.contains("such as github_mcp"), "{said}");
    }

    #[test]
    fn a_remote_server_starts_with_its_own_host() {
        assert_eq!(
            own_host("https://API.githubcopilot.com/mcp/"),
            vec!["api.githubcopilot.com"]
        );
        assert!(own_host(&program_url("files")).is_empty());
    }

    #[test]
    fn a_fact_host_is_a_bare_host() {
        assert!(valid_host("github.com"));
        assert!(!valid_host("https://github.com"));
        assert!(!valid_host("github.com/a"));
        assert!(!valid_host("GitHub.com"));
        assert!(!valid_host(""));
    }

    #[test]
    fn a_tools_verb_is_a_plain_name() {
        assert_eq!(verb_of("create_issue"), "create_issue");
        assert_eq!(verb_of("Create-Issue"), "create_issue");
        assert_eq!(verb_of("2fa.reset"), "t_2fa_reset");
        assert_eq!(verb_of(&"x".repeat(80)).len(), 48);
    }
}
