//! `fella-server migrate | init NAME | key renew --key-file PATH | serve`.
//!
//! - `migrate` installs or updates the server's schema and those of the
//!   libraries it uses, in one transaction: agent-coffer's, whose grants
//!   let runs use connectors' keys, agent-herald's, agent-shift's,
//!   agent-post's (rooms) and agent-lore's, where agents' memory is kept,
//!   as the role that owns the database (`FELLA_OWNER_DATABASE_URL`, or
//!   `FELLA_DATABASE_URL`), and with `FELLA_APP_ROLE` grants that role
//!   what the server and the broker need.
//! - `init NAME` makes the project and its first key, with every scope
//!   (`*`, those to come included), and, when `FELLA_SERVICES` names one
//!   service, a provider profile for it, called `FELLA_PROVIDER` (default
//!   `Local`) and offering `FELLA_MODELS`, separated by commas, the first
//!   for a new agent, and prints the key once. It refuses when a project
//!   exists. With
//!   `--key-file PATH` it writes the key to that file, readable by its
//!   owner alone, instead of printing it, and a second run with the file
//!   in place does nothing: a step a process manager can run every start.
//! - `invite NAME` invites a person to the project and prints the link
//!   they join the console with, at `FELLA_ORIGIN`, good once within 24
//!   hours (RFC 0060): the first person, or anyone, by whoever runs the
//!   server.
//! - `sign-in-link PERSON --keep|--remove` prints a new sign-in link for
//!   someone already in the project, by name or id, who stays the same
//!   person (RFC 0061): `--keep` their passkeys, after the server's address
//!   moved; `--remove` them with their recovery codes and sessions, after a
//!   lost device. Good once within 24 hours; for when nobody can sign in.
//! - `key renew --key-file PATH` replaces the key in that file with a new
//!   one carrying every scope and revokes the old: for a first key made
//!   before the server gained a scope.
//! - `serve` answers `/v1` on `FELLA_LISTEN` (default `127.0.0.1:7080`)
//!   with `FELLA_DATABASE_URL`; people's passkeys belong to `FELLA_ORIGIN`
//!   (default `http://localhost:7080`), the address their pages are at.
//!   Beside the API it runs the worker that starts runs' sessions, reading
//!   each provider profile's key from the variable the profile names.
//!   Connector actions are done by `fella-broker`, at
//!   `FELLA_BROKER_SOCKET` (default `~/.fella/broker/broker.sock`).

use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::ExitCode;

use agentfellows_server::{Api, pool, router};
use runtime::audit::Actor;
use runtime::keys;
use runtime::schema;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = match args.first().map(String::as_str) {
        Some("migrate") => migrate().await,
        Some("init") => match (args.get(1), args.get(2).map(String::as_str), args.get(3)) {
            (Some(name), None, None) => init(name, None).await,
            (Some(name), Some("--key-file"), Some(path)) => init(name, Some(Path::new(path))).await,
            _ => Err("usage: fella-server init NAME [--key-file PATH]".into()),
        },
        Some("serve") => serve().await,
        Some("invite") => match args.get(1..) {
            Some([name]) => invite(name).await,
            _ => Err("usage: fella-server invite NAME".into()),
        },
        Some("sign-in-link") => match args.get(1..) {
            Some([who, how]) if how == "--keep" || how == "--remove" => {
                sign_in_link(who, how == "--remove").await
            }
            _ => Err("usage: fella-server sign-in-link PERSON --keep|--remove".into()),
        },
        Some("key") => match (
            args.get(1).map(String::as_str),
            args.get(2).map(String::as_str),
            args.get(3),
        ) {
            (Some("renew"), Some("--key-file"), Some(path)) => renew(Path::new(path)).await,
            _ => Err("usage: fella-server key renew --key-file PATH".into()),
        },
        _ => Err(
            "usage: fella-server migrate | init NAME | invite NAME | sign-in-link PERSON --keep|--remove | key renew --key-file PATH | serve"
                .into(),
        ),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fella-server: {e}");
            ExitCode::FAILURE
        }
    }
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// A whole number of at least 1 from the environment, if set.
fn number(name: &str) -> Result<Option<i64>, String> {
    match var(name) {
        None => Ok(None),
        Some(v) => match v.trim().parse::<i64>() {
            Ok(n) if n >= 1 => Ok(Some(n)),
            _ => Err(format!("{name} is a whole number of at least 1, not {v:?}")),
        },
    }
}

/// Where the pages a person signs in from are served: passkeys belong to
/// this origin's host name.
fn origin() -> String {
    var("FELLA_ORIGIN").unwrap_or("http://localhost:7080".into())
}

fn database_url() -> Result<String, String> {
    var("FELLA_DATABASE_URL").ok_or_else(|| "set FELLA_DATABASE_URL".to_string())
}

/// The server's `Api` as the environment sets it, for every command that
/// works through the server's own code rather than only the database.
async fn open_api() -> Result<Api, String> {
    Api::new(
        pool(&database_url()?)?,
        &origin(),
        runtime::profiles::env_keys(&var("FELLA_SERVICES").unwrap_or_default()),
    )
    .await
}

async fn migrate() -> Result<(), String> {
    let url = match var("FELLA_OWNER_DATABASE_URL") {
        Some(url) => url,
        None => database_url()?,
    };
    let (mut client, conn) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
        .await
        .map_err(|e| format!("database: {e}"))?;
    tokio::spawn(conn);
    // Every schema, or none.
    let tx = client
        .transaction()
        .await
        .map_err(|e| format!("database: {e}"))?;
    schema::migrate_in(&tx).await.map_err(|e| e.to_string())?;
    agent_coffer::schema::migrate_in(&tx)
        .await
        .map_err(|e| e.to_string())?;
    agent_herald::migrate_in(&tx)
        .await
        .map_err(|e| e.to_string())?;
    agent_shift::migrate_in(&tx)
        .await
        .map_err(|e| e.to_string())?;
    agent_lore::migrate_in(&tx)
        .await
        .map_err(|e| e.to_string())?;
    agent_post::store::migrate_in(&tx)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| format!("database: {e}"))?;
    if let Some(role) = var("FELLA_APP_ROLE") {
        let grants = [
            schema::grant_sql(&role),
            agent_coffer::schema::grant_sql(&role),
            agent_herald::grant_sql(&role),
            agent_shift::grant_sql(&role),
            agent_lore::grant_sql(&role),
            agent_post::store::grant_sql(&role),
        ]
        .join("\n");
        client
            .batch_execute(&grants)
            .await
            .map_err(|e| format!("granting {role}: {e}"))?;
    }
    println!("fella-server: schema at version {}", schema::SCHEMA_VERSION);
    Ok(())
}

async fn init(name: &str, key_file: Option<&Path>) -> Result<(), String> {
    let api = open_api().await?;
    let mut conn = api.pool.get().await.map_err(|e| format!("database: {e}"))?;
    let tx = conn
        .transaction()
        .await
        .map_err(|e| format!("database: {e}"))?;
    if !keys::projects(&*tx)
        .await
        .map_err(|e| e.to_string())?
        .is_empty()
    {
        if let Some(path) = key_file
            && path.exists()
        {
            println!(
                "fella-server: a project exists; its key is in {}",
                path.display()
            );
            return Ok(());
        }
        return Err("a project exists already; make more keys through the API".into());
    }
    let actor = Actor {
        kind: "system".into(),
        id: "fella-server init".into(),
    };
    // The project and its first key together, or neither.
    let project = keys::create_project(&tx, &actor, name)
        .await
        .map_err(|e| e.to_string())?;
    // Every scope, those to come included.
    let scopes = vec![keys::EVERY_SCOPE.to_string()];
    let made = keys::create_key(&tx, &actor, &project.id, "first key", &scopes)
        .await
        .map_err(|e| e.to_string())?;
    // A system with one model service starts with a profile for it, so
    // its first agent can be made at once, by `fella agents add` or in
    // the console.
    let first = runtime::profiles::first_profile(
        &var("FELLA_SERVICES").unwrap_or_default(),
        var("FELLA_PROVIDER").as_deref(),
        &var("FELLA_MODELS").unwrap_or_default(),
    );
    if let Some(p) = first.clone() {
        runtime::profiles::create_in(&tx, &actor, &project.id, p)
            .await
            .map_err(|e| e.to_string())?;
    }
    // Written before the project is kept, so a key that could not be
    // written leaves no project behind without one.
    if let Some(path) = key_file {
        write_key(path, &made.secret)?;
    }
    tx.commit().await.map_err(|e| format!("database: {e}"))?;
    println!("project {} ({})", project.name, project.id);
    if let Some(p) = first {
        println!("its provider profile {}, for {}", p.name, p.service_url);
    }
    match key_file {
        Some(path) => println!(
            "its first key is in {}, readable by you alone",
            path.display()
        ),
        None => {
            println!("its first key, shown only now; keep it in your secret store:");
            println!("{}", made.secret);
        }
    }
    Ok(())
}

/// `invite NAME`: a person invited to the project by whoever runs the
/// server, and the link they join the console with (RFC 0060). The
/// invite is shown here once, as `POST /v1/people` answers it once.
async fn invite(name: &str) -> Result<(), String> {
    let api = open_api().await?;
    let mut conn = api.pool.get().await.map_err(|e| format!("database: {e}"))?;
    let tx = conn
        .transaction()
        .await
        .map_err(|e| format!("database: {e}"))?;
    let project = match keys::projects(&*tx)
        .await
        .map_err(|e| e.to_string())?
        .as_slice()
    {
        [one] => one.clone(),
        [] => return Err("no project yet: run fella-server init NAME first".into()),
        _ => {
            return Err("this database holds more than one project; invite through the API".into());
        }
    };
    let actor = Actor {
        kind: "system".into(),
        id: "fella-server invite".into(),
    };
    // From the server's shell, for the first person or when no one can
    // sign in: an admin (RFC 0061).
    let invited =
        runtime::people::invite(&tx, &actor, &project.id, name, runtime::people::Role::Admin)
            .await
            .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| format!("database: {e}"))?;
    println!(
        "{} is invited to {}. Open this link to join, once, by {}:",
        invited.person.name,
        project.name,
        invited.expires_at.format("%Y-%m-%d %H:%M UTC")
    );
    println!("{}/join#{}", origin().trim_end_matches('/'), invited.code);
    Ok(())
}

/// A new sign-in link for someone already in the only project, from the
/// server's shell: the way back when nobody can sign in (RFC 0061).
async fn sign_in_link(who: &str, remove_old: bool) -> Result<(), String> {
    let pool = pool(&database_url()?)?;
    let mut conn = pool.get().await.map_err(|e| format!("database: {e}"))?;
    let tx = conn
        .transaction()
        .await
        .map_err(|e| format!("database: {e}"))?;
    let project = match keys::projects(&*tx)
        .await
        .map_err(|e| e.to_string())?
        .as_slice()
    {
        [one] => one.clone(),
        [] => return Err("no project yet: run fella-server init NAME first".into()),
        _ => {
            return Err(
                "this database holds more than one project; make the link through the API".into(),
            );
        }
    };
    let person = runtime::people::find(&*tx, &project.id, who)
        .await
        .map_err(|e| e.to_string())?;
    let actor = Actor {
        kind: "system".into(),
        id: "fella-server sign-in-link".into(),
    };
    let made = runtime::people::sign_in_link(&tx, &actor, &project.id, &person.id, remove_old)
        .await
        .map_err(|e| e.to_string())?;
    tx.commit().await.map_err(|e| format!("database: {e}"))?;
    let old = if remove_old {
        "Their passkeys, recovery codes and sessions stopped working."
    } else {
        "Their passkeys still work where they were made."
    };
    println!(
        "A new sign-in link for {} in {}. {old} Open it once, by {}:",
        made.person.name,
        project.name,
        made.expires_at.format("%Y-%m-%d %H:%M UTC")
    );
    println!("{}/join#{}", origin().trim_end_matches('/'), made.code);
    Ok(())
}

/// Why people cannot make passkeys at `origin`, if they cannot: browsers
/// make them only at `https://` with a domain name, or at `localhost`.
fn origin_warning(origin: &str) -> Option<String> {
    let (scheme, rest) = origin.split_once("://")?;
    let host = rest.split(['/', ':']).next().unwrap_or("");
    let local = host == "localhost" || host.ends_with(".localhost");
    let address = host.parse::<std::net::Ipv4Addr>().is_ok() || host.starts_with('[');
    if local {
        return None;
    }
    if address {
        return Some(format!(
            "FELLA_ORIGIN is {origin}, an IP address: browsers make no passkeys there, so nobody can sign in. Use https:// with a domain name, or localhost through a tunnel"
        ));
    }
    if scheme != "https" {
        return Some(format!(
            "FELLA_ORIGIN is {origin}: browsers make passkeys only at https:// with a domain name, or at localhost, so nobody can sign in there"
        ));
    }
    None
}

/// The host of an `http(s)://host[:port]/...` address, without its port.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split('/').next().unwrap_or("");
    // An IPv6 address is written in brackets, its port after them.
    match authority.strip_prefix('[') {
        Some(inner) => inner.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    }
}

/// Whether a host is this machine's own: no other machine reaches it.
fn is_loopback(host: &str) -> bool {
    host == "localhost"
        || host.ends_with(".localhost")
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|ip| ip.is_loopback())
}

/// Whether a host is a Kubernetes Service's name, reached on the cluster's
/// own network, as the Helm chart's server is by its sandbox hosts.
fn in_cluster(host: &str) -> bool {
    host.ends_with(".svc") || host.ends_with(".svc.cluster.local")
}

/// Why a sandbox host may not reach the server, if it may not (RFC 0062):
/// a session on another machine calls the server back at `tools_url`, for
/// its tools, inputs and skills, so that address must be one the host
/// reaches, and encrypted on its way there. `services` is
/// `FELLA_SERVICES`, `VARIABLE=URL` pairs separated by commas.
fn tools_url_warnings(tools_url: &str, services: &str) -> Vec<String> {
    let elsewhere: Vec<&str> = services
        .split(',')
        .filter_map(|pair| pair.trim().split_once('=').map(|(_, url)| url.trim()))
        .filter(|url| !is_loopback(host_of(url)))
        .collect();
    let mut warnings = Vec::new();
    if elsewhere.is_empty() {
        return warnings;
    }
    if is_loopback(host_of(tools_url)) {
        warnings.push(format!(
            "FELLA_SERVICES names a sandbox host on another machine ({}), but FELLA_TOOLS_URL is {tools_url}, this machine's own address: its sessions cannot call their tools or read their inputs. Set FELLA_TOOLS_URL to the server's address that host reaches, such as https://agents.example.com/v1/tools",
            elsewhere.join(", ")
        ));
    } else if !tools_url.starts_with("https://") && !in_cluster(host_of(tools_url)) {
        warnings.push(format!(
            "FELLA_TOOLS_URL is {tools_url}: sessions on another machine send their runs' tokens to it unencrypted. Put the server behind TLS and use its https:// address"
        ));
    }
    for url in elsewhere.iter().filter(|url| !url.starts_with("https://")) {
        warnings.push(format!(
            "FELLA_SERVICES names {url}: the server sends that host its key unencrypted. Put the host behind TLS and use its https:// address"
        ));
    }
    warnings
}

/// `key renew --key-file PATH`: the key in the file replaced by a new one
/// carrying every scope, the old revoked, in one transaction; the file is
/// written before the change is kept, so a file that could not be written
/// leaves the old key working.
async fn renew(path: &Path) -> Result<(), String> {
    let old = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let api = open_api().await?;
    let mut conn = api.pool.get().await.map_err(|e| format!("database: {e}"))?;
    let tx = conn
        .transaction()
        .await
        .map_err(|e| format!("database: {e}"))?;
    let actor = Actor {
        kind: "system".into(),
        id: "fella-server key renew".into(),
    };
    let made = keys::renew(&tx, &actor, old.trim())
        .await
        .map_err(|e| e.to_string())?;
    write_key(path, &made.secret)?;
    tx.commit().await.map_err(|e| format!("database: {e}"))?;
    println!(
        "the key in {} is renewed with every scope; the old one is revoked",
        path.display()
    );
    Ok(())
}

/// Writes a key to `path`, made with mode 600 in a folder made with mode
/// 700 when missing, so no other user can read it.
fn write_key(path: &Path, key: &str) -> Result<(), String> {
    let shown = path.display();
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("{shown}: {e}"))?;
    // A file that was there already keeps its mode when opened: set it.
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
        .map_err(|e| format!("{shown}: {e}"))?;
    writeln!(file, "{key}").map_err(|e| format!("{shown}: {e}"))
}

async fn serve() -> Result<(), String> {
    // A setting renamed in 0.2.0 is refused, so a system that still sets
    // the old name learns the new one at once (RFC 0065).
    if var("FELLA_AGENT_PLACES").is_some() {
        return Err("FELLA_AGENT_PLACES is now FELLA_AGENT_MAX_RUNS: rename it".into());
    }
    // Warned, and still started: tests and tunnels run at such addresses
    // (RFC 0061).
    if let Some(warning) = origin_warning(&origin()) {
        eprintln!("fella-server: warning: {warning}");
    }
    let mut api = open_api().await?;
    // Passkeys at more than one address, such as the console at the
    // server's own beside an application's pages (RFC 0060).
    let others: Vec<String> = var("FELLA_PASSKEY_ORIGINS")
        .unwrap_or_default()
        .split(',')
        .map(|o| o.trim().to_string())
        .filter(|o| !o.is_empty())
        .collect();
    let domain = var("FELLA_PASSKEY_DOMAIN");
    if domain.is_some() || !others.is_empty() {
        api.passkeys = std::sync::Arc::new(
            agentfellows_server::passkeys::Passkeys::with(&origin(), domain.as_deref(), &others)
                .map_err(|e| format!("passkeys: {e}"))?,
        );
    }
    // The console at `/`, unless turned off (RFC 0060).
    api.console = var("FELLA_CONSOLE").as_deref() != Some("off");
    // An application on this machine or its network is reached only when
    // it is at the origin or listed.
    let private = var("FELLA_PRIVATE_ADDRESSES").unwrap_or_default();
    api.http = runtime::outbound::Outbound::new(&format!("{},{private}", origin()))
        .map_err(|e| format!("FELLA_PRIVATE_ADDRESSES: {e}"))?;
    let listen = var("FELLA_LISTEN").unwrap_or("127.0.0.1:7080".into());
    // agent-workspace reaches the tool service on this machine, where the
    // server listens, and calls `/mcp` under it; the origin is where
    // people's pages are, which may be an application's own address.
    api.tools_url = var("FELLA_TOOLS_URL").unwrap_or(format!("http://{listen}/v1/tools"));
    // A pool of sandbox hosts on Hetzner Cloud, started on demand
    // (RFC 0062, section 4a), when a token is set.
    if let Some(config) = runtime::host_pool::Config::from(var).map_err(|e| e.to_string())? {
        let host_pool = runtime::host_pool::start(config).map_err(|e| e.to_string())?;
        let c = &host_pool.config;
        eprintln!(
            "fella-server: a pool of {} to {} sandbox hosts on Hetzner Cloud, {} in {}",
            c.min, c.max, c.server_type, c.location
        );
    }
    // The authority that signs sandbox hosts' certificates, when a cluster
    // made its own (RFC 0062).
    if let Some(path) = var("FELLA_SERVICES_CA") {
        let pem = std::fs::read(&path).map_err(|e| format!("FELLA_SERVICES_CA, {path}: {e}"))?;
        runtime::profiles::trust_services_ca(pem).map_err(|e| e.to_string())?;
    }
    // Warned, and still started, as for the origin.
    for warning in tools_url_warnings(&api.tools_url, &var("FELLA_SERVICES").unwrap_or_default()) {
        eprintln!("fella-server: warning: {warning}");
    }
    // Each project's plugins (RFC 0053), in the server's own folder, never
    // the project's files.
    api.plugins.dir = match var("FELLA_PLUGINS_DIR") {
        Some(dir) => dir.into(),
        None => std::path::PathBuf::from(var("HOME").unwrap_or("/".into())).join(".fella/plugins"),
    };
    // Where a plugin's scan looks its libraries up (RFC 0058): OSV's own
    // server unless `FELLA_OSV_URL` names another; `off` looks nothing up.
    api.plugins.osv = match var("FELLA_OSV_URL").as_deref() {
        Some("off") => None,
        Some(url) => Some(url.to_string()),
        _ => Some(runtime::plugin_libraries::OSV.to_string()),
    };
    // Where a service's API description is found by its domain (RFC 0070):
    // APIs.guru's directory unless `FELLA_APIS_GURU_URL` names another;
    // `off` looks nothing up.
    api.directory = match var("FELLA_APIS_GURU_URL").as_deref() {
        Some("off") => None,
        Some(url) => Some(agent_armory::directory::Directory::at(url)),
        _ => Some(agent_armory::directory::Directory::apis_guru()),
    };
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .map_err(|e| format!("listening on {listen}: {e}"))?;
    println!("fella-server: serving /v1 on http://{listen}");
    // Rooms (RFC 0021): agent-post's store in the schema migrate installed.
    api.post = Some(
        agent_post::store::Store::open(&agent_post::store::in_schema(&database_url()?))
            .await
            .map_err(|e| format!("rooms: {e}"))?,
    );
    // Agents' wakes become shifts, each a run, beside the API; a room
    // run's answer is said in its room. Every run is admitted there
    // (RFC 0035): FELLA_MAX_RUNS at once across the server, and
    // FELLA_AGENT_MAX_RUNS at once for one agent when set.
    let places = runtime::wakes::Places {
        max_runs: number("FELLA_MAX_RUNS")?.unwrap_or(runtime::wakes::MAX_SHIFTS),
        per_agent: number("FELLA_AGENT_MAX_RUNS")?,
    };
    let wakes = runtime::wakes::start_with(
        &database_url()?,
        api.pool.clone(),
        api.post.clone(),
        places,
        api.http.clone(),
        std::future::pending(),
    )
    .await
    .map_err(|e| e.to_string())?;
    // No new run starts while the machine's free memory, out of 100, is
    // below FELLA_MIN_FREE_MEMORY (RFC 0036); 0 turns the watch off.
    let floor = match var("FELLA_MIN_FREE_MEMORY") {
        None => runtime::limits::MIN_FREE_MEMORY,
        Some(v) => v
            .trim()
            .parse::<u8>()
            .ok()
            .filter(|n| *n < 100)
            .ok_or_else(|| format!("FELLA_MIN_FREE_MEMORY is 0 to 99, not {v:?}"))?,
    };
    if floor > 0 {
        tokio::spawn(runtime::limits::watch_memory(wakes.clone(), floor));
    }
    api.wakes = Some(wakes);
    // Notices are routed and sent beside the API, every second.
    api.notices_sent = Some(agentfellows_server::run_notices(&api.pool).await?);
    // Runs are started and followed beside the API, every second.
    tokio::spawn(agentfellows_server::run_worker(
        api.clone(),
        std::time::Duration::from_secs(1),
    ));
    axum::serve(listener, router(api))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::{origin_warning, tools_url_warnings};

    #[test]
    fn a_sandbox_host_elsewhere_needs_an_address_it_reaches() {
        let local = "http://127.0.0.1:7080/v1/tools";
        let public = "https://agents.example.com/v1/tools";
        // Every host on this machine: nothing to say, whatever the address.
        for services in [
            "",
            "FELLA_AW_KEY=http://127.0.0.1:7171",
            "K=http://localhost:7171,L=http://[::1]:7172",
        ] {
            assert!(tools_url_warnings(local, services).is_empty(), "{services}");
        }
        // A host elsewhere, reached by https, calling back at https: quiet.
        assert!(tools_url_warnings(public, "K=https://sandbox-1.example.com").is_empty());
        // Calling back at this machine's own address: unreachable.
        let w = tools_url_warnings(local, "K=https://sandbox-1.example.com");
        assert_eq!(w.len(), 1, "{w:?}");
        assert!(
            w[0].contains("sandbox-1.example.com") && w[0].contains("cannot call"),
            "{w:?}"
        );
        // In a cluster, at the server's Service: on the cluster's network.
        assert!(
            tools_url_warnings(
                "http://af.default.svc:7080/v1/tools",
                "K=https://af-sandboxes:7171"
            )
            .is_empty()
        );
        // Unencrypted either way.
        let w = tools_url_warnings("http://10.0.0.2:7080/v1/tools", "K=http://10.0.0.5:7171");
        assert_eq!(w.len(), 2, "{w:?}");
        assert!(
            w[0].contains("unencrypted") && w[1].contains("10.0.0.5"),
            "{w:?}"
        );
    }

    #[test]
    fn only_an_address_that_holds_passkeys_passes_quietly() {
        for quiet in [
            "https://console.example.com",
            "http://localhost:7080",
            "https://app.localhost",
        ] {
            assert_eq!(origin_warning(quiet), None, "{quiet}");
        }
        for warned in [
            "http://console.example.com",
            "http://10.0.0.5:7080",
            "https://192.168.1.4",
            "http://127.0.0.1:7080",
        ] {
            assert!(origin_warning(warned).is_some(), "{warned}");
        }
    }
}
