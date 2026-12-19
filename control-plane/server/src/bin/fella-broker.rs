//! `fella-broker serve`: the only program that reads the projects' keys
//! (RFC 0002). `fella-server` asks it, over a Unix socket only their user
//! can open, to do one connector action on a grant, and gets back what
//! came of it, never the key.
//!
//! `fella-broker run --project ID --env VAR=secret [--env ...] -- program
//! args...` hands a model provider's key to the one program that needs it
//! (RFC 0009): it reads each key from the same store, records
//! `secret.handed` in the project's chain, and replaces itself with the
//! program, the key only in that program's environment. It refuses a key
//! that is not a `models` connection's, so a `fella.toml` cannot hand out
//! any other. It reads the same variables as `serve` and takes them out
//! of the program's environment.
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
//! - `FELLA_RELAY_MODEL_KEY` and `FELLA_RELAY_MODEL_URL` (default
//!   `https://api.anthropic.com`): the model provider sandbox hosts the
//!   server starts call through its relay (RFC 0062, section 4b), and its
//!   key, which only this program holds.

use std::path::PathBuf;
use std::process::ExitCode;

use agentfellows_server::broker::{self, Broker, Wanted};
use agentfellows_server::pool;
use runtime::secrets::SecretStore;
use runtime::web::Engine;

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let done = match args.first().map(String::as_str) {
        Some("serve") if args.len() == 1 => serve().await,
        Some("run") => run(&args[1..]).await,
        _ => Err(USAGE.into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fella-broker: {e}");
            ExitCode::FAILURE
        }
    }
}

const USAGE: &str = "usage: fella-broker serve | fella-broker run --project ID [--env VAR=secret ...] [--env-if-set VAR=secret ...] -- program [args...]";

/// What `run` was asked: the project, the variables and the keys to put in
/// them, and the program with its arguments.
#[derive(Debug, PartialEq)]
struct RunArgs {
    project: String,
    env: Vec<Wanted>,
    command: Vec<String>,
}

/// Reads `run`'s arguments, which end at the first `--`.
fn run_args(args: &[String]) -> Result<RunArgs, String> {
    let (mut project, mut env, mut i) = (None, Vec::new(), 0);
    while i < args.len() {
        match args[i].as_str() {
            "--project" => {
                project = Some(args.get(i + 1).ok_or("--project needs an id")?.clone());
                i += 2;
            }
            flag @ ("--env" | "--env-if-set") => {
                let pair = args
                    .get(i + 1)
                    .ok_or_else(|| format!("{flag} needs VAR=secret"))?;
                let (var, secret) = pair
                    .split_once('=')
                    .filter(|(v, s)| !v.is_empty() && !s.is_empty())
                    .ok_or_else(|| format!("{flag} takes VAR=secret, not {pair}"))?;
                env.push(Wanted {
                    var: var.to_string(),
                    secret: secret.to_string(),
                    required: flag == "--env",
                });
                i += 2;
            }
            "--" => {
                let command = args[i + 1..].to_vec();
                let project = project.ok_or("--project is needed")?;
                if env.is_empty() {
                    return Err("give at least one --env or --env-if-set VAR=secret".into());
                }
                if command.is_empty() {
                    return Err("give the program to run after --".into());
                }
                return Ok(RunArgs {
                    project,
                    env,
                    command,
                });
            }
            other => return Err(format!("{other}: {USAGE}")),
        }
    }
    Err(format!("the program comes after --: {USAGE}"))
}

/// The variables the broker is configured with. The program has no use
/// for them, and the database's address holds a password.
const BROKER_ENV: &[&str] = &[
    "FELLA_DATABASE_URL",
    "FELLA_BROKER_SOCKET",
    "FELLA_SECRETS_STORE",
    "FELLA_SECRETS_FILE",
    "FELLA_KEYCHAIN_SERVICE",
    "FELLA_GOOGLE_PROJECT",
    "FELLA_RELAY_MODEL_KEY",
    "FELLA_RELAY_MODEL_URL",
];

/// Reads and records the keys, then becomes the program with them in its
/// environment. Returns only if that failed.
async fn run(args: &[String]) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    let asked = run_args(args)?;
    let url = var("FELLA_DATABASE_URL").ok_or("set FELLA_DATABASE_URL")?;
    let pool = pool(&url)?;
    let broker = Broker::new(pool.clone(), store().await?);
    let handed = broker
        .hand_over(&asked.project, &asked.command[0], &asked.env)
        .await?;
    pool.close();
    let mut program = std::process::Command::new(&asked.command[0]);
    program.args(&asked.command[1..]);
    for name in BROKER_ENV {
        program.env_remove(name);
    }
    for (name, key) in &handed {
        program.env(name, key.expose());
    }
    // exec replaces this process, so the program is the one that holds the
    // key and nothing of the broker stays behind. It returns only on error.
    let why = program.exec();
    Err(format!("starting {}: {why}", asked.command[0]))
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
    // The model sandbox hosts call through the server's relay.
    if let Some(key) = var("FELLA_RELAY_MODEL_KEY") {
        let url = var("FELLA_RELAY_MODEL_URL").unwrap_or("https://api.anthropic.com".into());
        broker = broker.with_relay(&url, agent_coffer::Secret::new(key.trim()));
        eprintln!("fella-broker: relaying sandbox hosts' model calls to {url}");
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

#[cfg(test)]
mod tests {
    use super::*;

    fn words(s: &str) -> Vec<String> {
        s.split(' ').map(String::from).collect()
    }

    #[test]
    fn run_reads_its_arguments() {
        let got = run_args(&words(
            "--project p1 --env AW_KEY=deepseek_api_key --env B=openai_api_key -- aw serve --port 7172",
        ))
        .unwrap();
        assert_eq!(got.project, "p1");
        let want = |var: &str, secret: &str, required| Wanted {
            var: var.into(),
            secret: secret.into(),
            required,
        };
        assert_eq!(
            got.env,
            [
                want("AW_KEY", "deepseek_api_key", true),
                want("B", "openai_api_key", true)
            ]
        );
        let optional = run_args(&words(
            "--project p1 --env-if-set D=deepseek_api_key -- aw serve",
        ))
        .unwrap();
        assert_eq!(optional.env, [want("D", "deepseek_api_key", false)]);
        assert_eq!(got.command, words("aw serve --port 7172"));
        for bad in [
            "--env A=b -- aw",
            "--project p -- aw",
            "--project p --env A=b",
            "--project p --env A=b --",
            "--project p --env A -- aw",
            "--project p --env =b -- aw",
            "--project p --env-if-set A -- aw",
            "--project p --bogus -- aw",
        ] {
            assert!(run_args(&words(bad)).is_err(), "{bad}");
        }
    }
}
