//! `fella-broker serve`: the only program that reads the projects' keys
//! (RFC 0002). `fella-server` asks it, over a Unix socket only their user
//! can open, to do one connector action on a grant, and gets back what
//! came of it, never the key.
//!
//! - `FELLA_DATABASE_URL`: the server's database, for grants and the
//!   record of each use.
//! - `FELLA_BROKER_SOCKET`: where it listens (default
//!   `~/.fella/broker/broker.sock`).
//! - `FELLA_SECRETS_STORE`: `file` (the default), `keychain` (macOS) or
//!   `google`; `FELLA_SECRETS_FILE` (default `~/.config/fella/secrets`),
//!   `FELLA_KEYCHAIN_SERVICE` (default `fella`) and `FELLA_GOOGLE_PROJECT`
//!   say where.
//! - `FELLA_BRAVE_URL` and `FELLA_DEEPSEEK_URL`: the search engines'
//!   addresses, for stand-ins in tests and trials.

use std::path::PathBuf;
use std::process::ExitCode;

use agentfellows_server::broker::{self, Broker};
use agentfellows_server::pool;
use runtime::secrets::SecretStore;
use runtime::web::Engine;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = match args.first().map(String::as_str) {
        Some("serve") if args.len() == 1 => serve().await,
        _ => Err("usage: fella-broker serve".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fella-broker: {e}");
            ExitCode::FAILURE
        }
    }
}

fn var(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.trim().is_empty())
}

/// The store `FELLA_SECRETS_STORE` names.
async fn store() -> Result<SecretStore, String> {
    match var("FELLA_SECRETS_STORE").as_deref().unwrap_or("file") {
        "file" => {
            let path = match var("FELLA_SECRETS_FILE") {
                Some(p) => PathBuf::from(p),
                None => PathBuf::from(var("HOME").ok_or("set HOME or FELLA_SECRETS_FILE")?)
                    .join(".config/fella/secrets"),
            };
            Ok(SecretStore::file(path))
        }
        #[cfg(target_os = "macos")]
        "keychain" => Ok(SecretStore::keychain(
            &var("FELLA_KEYCHAIN_SERVICE").unwrap_or("fella".into()),
        )),
        "google" => {
            let project = var("FELLA_GOOGLE_PROJECT").ok_or("google needs FELLA_GOOGLE_PROJECT")?;
            SecretStore::google(&project).await
        }
        other => Err(format!(
            "FELLA_SECRETS_STORE is file, keychain (macOS) or google, not {other}"
        )),
    }
}

/// Refuses to start with a store it cannot read: a file others can reach
/// or that is malformed, or a Google project it cannot list. Only how many
/// keys there are is printed, never their names.
async fn serve() -> Result<(), String> {
    let url = var("FELLA_DATABASE_URL").ok_or("set FELLA_DATABASE_URL")?;
    let pool = pool(&url)?;
    let store = store().await?;
    let names = store.names().await.map_err(|e| e.to_string())?;
    eprintln!("fella-broker: {}: {} key(s)", store.describe(), names.len());
    let mut broker = Broker::new(pool.clone(), store);
    // Stand-ins for the engines, for tests and trials.
    if let Some(url) = var("FELLA_BRAVE_URL") {
        broker = broker.with_search_url(Engine::Brave, &url);
    }
    if let Some(url) = var("FELLA_DEEPSEEK_URL") {
        broker = broker.with_search_url(Engine::DeepSeek, &url);
    }
    // Keys set before connections get their connection's name, once.
    let renamed = broker.rename_keys().await?;
    if renamed > 0 {
        eprintln!("fella-broker: renamed {renamed} key(s) to their connections' names");
    }
    let socket = runtime::broker::default_socket()?;
    let listener = broker::bind(&socket)?;
    eprintln!("fella-broker: listening on {}", socket.display());
    let done = broker::serve(broker, listener, async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await;
    let _ = std::fs::remove_file(&socket);
    pool.close();
    done
}
