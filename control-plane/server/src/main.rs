//! `fella-server migrate | init NAME | serve`.
//!
//! - `migrate` installs or updates the server's schema and those of the
//!   libraries it uses: agent-coffer's, whose grants let runs use
//!   connectors' keys, agent-herald's, agent-shift's and agent-lore's,
//!   where agents' memory is kept, in one transaction, as
//!   the role that owns the database (`FELLA_OWNER_DATABASE_URL`, or
//!   `FELLA_DATABASE_URL`), and with `FELLA_APP_ROLE` grants that role
//!   what the server and the broker need.
//! - `init NAME` makes the project and its first key, with every scope,
//!   and prints the key once. It refuses when a project exists. With
//!   `--key-file PATH` it writes the key to that file, readable by its
//!   owner alone, instead of printing it, and a second run with the file
//!   in place does nothing: a step a process manager can run every start.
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
use runtime::keys::{self, SCOPES};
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
        _ => Err("usage: fella-server migrate | init NAME | serve".into()),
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

/// Where the pages a person signs in from are served: passkeys belong to
/// this origin's host name.
fn origin() -> String {
    var("FELLA_ORIGIN").unwrap_or("http://localhost:7080".into())
}

fn database_url() -> Result<String, String> {
    var("FELLA_DATABASE_URL").ok_or_else(|| "set FELLA_DATABASE_URL".to_string())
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
    tx.commit().await.map_err(|e| format!("database: {e}"))?;
    if let Some(role) = var("FELLA_APP_ROLE") {
        let grants = [
            schema::grant_sql(&role),
            agent_coffer::schema::grant_sql(&role),
            agent_herald::grant_sql(&role),
            agent_shift::grant_sql(&role),
            agent_lore::grant_sql(&role),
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
    let api = Api::new(
        pool(&database_url()?)?,
        &origin(),
        runtime::profiles::env_keys(),
    )
    .await?;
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
    let scopes: Vec<String> = SCOPES.iter().map(|s| s.to_string()).collect();
    let made = keys::create_key(&tx, &actor, &project.id, "first key", &scopes)
        .await
        .map_err(|e| e.to_string())?;
    // Written before the project is kept, so a key that could not be
    // written leaves no project behind without one.
    if let Some(path) = key_file {
        write_key(path, &made.secret)?;
    }
    tx.commit().await.map_err(|e| format!("database: {e}"))?;
    println!("project {} ({})", project.name, project.id);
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
    let api = Api::new(
        pool(&database_url()?)?,
        &origin(),
        runtime::profiles::env_keys(),
    )
    .await?;
    let mut api = api;
    let listen = var("FELLA_LISTEN").unwrap_or("127.0.0.1:7080".into());
    // agent-workspace reaches the tool service on this machine, where the
    // server listens, and calls `/mcp` under it; the origin is where
    // people's pages are, which may be an application's own address.
    api.tools_url = var("FELLA_TOOLS_URL").unwrap_or(format!("http://{listen}/v1/tools"));
    let listener = tokio::net::TcpListener::bind(&listen)
        .await
        .map_err(|e| format!("listening on {listen}: {e}"))?;
    println!("fella-server: serving /v1 on http://{listen}");
    // Agents' wakes become shifts, each a run, beside the API.
    runtime::wakes::start(&database_url()?, api.pool.clone(), std::future::pending())
        .await
        .map_err(|e| e.to_string())?;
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
