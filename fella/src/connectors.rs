//! `fella connectors`: connectors, the services agents act on through the
//! broker. `draft` writes a connector from a service's API description,
//! and `stand-in` answers like the service from the same description
//! (control-plane RFC 0059), each with armory's library and no server.
//! `add`, `update`, `list` and `show` keep the project's own connectors
//! through the server (RFC 0070): drafted here, saved there, approved by
//! an admin. A description is a file, an `https://` address, or a
//! service's domain looked up in the APIs.guru directory (RFC 0070,
//! section 1). `draft --piece` drafts a connector that runs an
//! Activepieces piece, from its published metadata (RFC 0070, step 5).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_armory::directory::{self, Directory};
use agent_armory::draft::{self, Options};
use agent_armory::pieces;
use agent_armory::stand_in::{self, StandIn};
use serde_json::Value;

use agentfellows_client::{NewProjectConnector, ProjectConnector};

use crate::args::Args;
use crate::ask;
use crate::server::{self, Server};

pub const HELP: &str = "fella connectors: connectors, the services agents act on

usage:
  fella connectors draft DESCRIPTION [--api NAME] [--name NAME]
                         [--category CATEGORY] [--only ID_OR_TAG,...]
                         [--base https://...] [--out DIR]
                                a connector and its provider from an OpenAPI 3
                                description: a JSON file, an https address, or
                                a service's domain, such as stripe.com
  fella connectors draft --piece PACKAGE[@VERSION] --host HOST,... [--name NAME]
                         [--out DIR]
                                a connector that runs an Activepieces piece, from
                                its published metadata, its requests allowed to
                                the hosts named alone
  fella connectors stand-in DESCRIPTION [--port N]
                                a local server answering like the service, from
                                the same description, until Ctrl-C

the project's own connectors, through its server:
  fella connectors add DESCRIPTION [--api NAME] [--name NAME] [--only ...]
                                drafted from a description and saved, version 1
  fella connectors add --piece PACKAGE[@VERSION] --host HOST,... [--name NAME]
                                drafted from a piece and saved, version 1
  fella connectors add --connector FILE --provider FILE
                                saved from files, such as an edited draft
  fella connectors update NAME --connector FILE --provider FILE
                                a new version, which waits for an admin
  fella connectors list
  fella connectors show NAME [--version N]

A domain is looked up in the APIs.guru directory (FELLA_APIS_GURU_URL names
another): its API's OpenAPI 3 description, fetched from the directory only.
A domain with several APIs lists them, and --api names one, such as
googleapis.com --api drive. DESCRIPTION is a domain for stand-in and add too.

A piece, such as @activepieces/piece-slack@0.24.4, is drafted from the
metadata Activepieces publishes (FELLA_PIECES_URL names another place, off
turns it off); no code of the piece runs. The broker runs it later, in a
sandbox whose only way out is a proxy that puts the key in.

draft writes DIR/providers/NAME.toml and DIR/connectors/NAME.toml (DIR is .
unless given), never over a file that exists, and lists what a person checks
before the connector is used.

stand-in listens on 127.0.0.1 only (port 8790 unless given). It answers each
operation with its example, or one made from its schema, accepts any key and
checks only the request's shape. Point a connection at it with its connector's
base setting, `api` in a drafted connector: http://127.0.0.1:PORT.

Neither needs a server.

A project's connector is used by no agent until an admin approves a version,
with a passkey: approving says where its key may be sent.

options:
  --json              print the server's answer as JSON
  -c, --config FILE   the system's fella.toml, for the server's address and key
";

/// The stand-in's port unless `--port` gives one.
const STAND_IN_PORT: u16 = 8790;

/// The options `connectors` takes, each with a value.
const WITH_VALUE: &[&str] = &[
    "--name",
    "--category",
    "--only",
    "--base",
    "--out",
    "--port",
    "--connector",
    "--provider",
    "--version",
    "--api",
    "--piece",
    "--host",
];

pub fn run(args: &[String]) -> Result<(), String> {
    let a = Args::read(args, WITH_VALUE, &["--json"])?;
    let Some((command, rest)) = a.words.split_first() else {
        print!("{HELP}");
        return Ok(());
    };
    match command.as_str() {
        "help" => {
            print!("{HELP}");
            Ok(())
        }
        "draft" if a.value("--piece").is_some() => {
            if !rest.is_empty() {
                return Err("--piece drafts from a piece alone; give no DESCRIPTION".into());
            }
            let out = PathBuf::from(a.value("--out").unwrap_or("."));
            let (made, _) = server::block_on(piece_draft(&a))??;
            write_files(&made, &out)
        }
        "draft" => {
            let [source] = rest else {
                return Err(
                    "usage: fella connectors draft DESCRIPTION; see fella connectors help".into(),
                );
            };
            let out = PathBuf::from(a.value("--out").unwrap_or("."));
            write_draft(source, a.value("--api"), options(&a), &out)
        }
        "stand-in" => {
            let [source] = rest else {
                return Err(
                    "usage: fella connectors stand-in DESCRIPTION; see fella connectors help"
                        .into(),
                );
            };
            let port = match a.value("--port") {
                Some(p) => p.parse().map_err(|_| format!("--port {p} is not a port"))?,
                None => STAND_IN_PORT,
            };
            run_stand_in(source, a.value("--api"), port)
        }
        "add" => {
            let new = match rest {
                [] if a.value("--piece").is_some() => {
                    let (made, source) = server::block_on(piece_draft(&a))??;
                    NewProjectConnector {
                        connector: made.connector_toml,
                        provider: made.provider_toml,
                        notes: made.notes,
                        source: Some(source),
                    }
                }
                [source] => drafted(source, a.value("--api"), options(&a))?,
                [] => from_files(&a)?,
                _ => {
                    return Err(
                        "usage: fella connectors add DESCRIPTION; see fella connectors help".into(),
                    );
                }
            };
            let server = server::find(&a.config())?;
            let saved = server::block_on(server.client.add_project_connector(&new))?.map_err(
                |e| match e.code() {
                    Some("conflict") => format!(
                        "{}\na new version of the project's own connector is saved with fella \
                         connectors update NAME --connector FILE --provider FILE",
                        server.explain(e)
                    ),
                    _ => server.explain(e),
                },
            )?;
            print_saved(&saved, a.has("--json"))
        }
        "update" => {
            let [name] = rest else {
                return Err(
                    "usage: fella connectors update NAME --connector FILE --provider FILE".into(),
                );
            };
            let new = from_files(&a)?;
            let server = server::find(&a.config())?;
            let saved = server::block_on(server.client.save_project_connector(name, &new))?
                .map_err(|e| server.explain(e))?;
            print_saved(&saved, a.has("--json"))
        }
        "list" => list(&server::find(&a.config())?, a.has("--json")),
        "show" => {
            let [name] = rest else {
                return Err("usage: fella connectors show NAME [--version N]".into());
            };
            let version = a
                .value("--version")
                .map(|v| {
                    v.parse()
                        .map_err(|_| "--version needs a number".to_string())
                })
                .transpose()?;
            show(&server::find(&a.config())?, name, version, a.has("--json"))
        }
        other => Err(format!(
            "unknown command connectors {other}; see fella connectors help"
        )),
    }
}

/// What `draft`'s options say. `--only` takes names split by commas.
fn options(a: &Args) -> Options {
    Options {
        name: a.value("--name").map(String::from),
        category: a.value("--category").map(String::from),
        base: a.value("--base").map(String::from),
        source: None,
        only: a
            .value("--only")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect(),
    }
}

/// The description `source` names: a file, an `https://` address, or a
/// service's domain, looked up in the APIs.guru directory with `api`
/// naming one of the domain's APIs. Answers it, and its address when it
/// came from one, which the draft's header names; a file's path is left
/// out, as it says where it lies on this machine only.
async fn described(source: &str, api: Option<&str>) -> Result<(Value, Option<String>), String> {
    if Path::new(source).exists() || !directory::is_domain(source) {
        if api.is_some() {
            return Err("--api names one of a domain's APIs; give a domain".into());
        }
        let address = source.starts_with("https://").then(|| source.to_string());
        return Ok((draft::read_description(source).await?, address));
    }
    let d = match std::env::var("FELLA_APIS_GURU_URL") {
        Ok(base) if !base.is_empty() => Directory::at(&base),
        _ => Directory::apis_guru(),
    };
    let found = d.find(source, api).await?;
    eprintln!("{source}: {} ({}) in APIs.guru", found.title, found.key);
    let description = d.description(&found).await?;
    Ok((description, Some(found.url)))
}

/// The draft of the description `source` names, its header naming where
/// it came from.
async fn draft_of(
    source: &str,
    api: Option<&str>,
    mut options: Options,
) -> Result<(draft::Draft, Option<String>), String> {
    let (description, address) = described(source, api).await?;
    options.source = address.clone();
    Ok((draft::draft(&description, &options).await?, address))
}

/// A connector drafted from the piece `--piece` names, its requests
/// allowed to the hosts `--host` names (control-plane RFC 0070, step 5),
/// and where its metadata came from.
async fn piece_draft(a: &Args) -> Result<(draft::Draft, String), String> {
    let named = a.value("--piece").unwrap_or_default();
    // A scoped package starts with @; a version follows the last one.
    let (package, version) = match named.rfind('@') {
        Some(at) if at > 0 => (&named[..at], Some(&named[at + 1..])),
        _ => (named, None),
    };
    let base = match std::env::var("FELLA_PIECES_URL") {
        Ok(v) if v == "off" => return Err("FELLA_PIECES_URL is off: no piece is looked up".into()),
        Ok(v) if !v.is_empty() => v,
        _ => pieces::METADATA.to_string(),
    };
    let meta = pieces::metadata(&base, package, version).await?;
    let hosts: Vec<String> = a
        .value("--host")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|h| !h.is_empty())
        .map(String::from)
        .collect();
    let made = pieces::draft(&meta, &hosts, a.value("--name"))?;
    let version = meta["version"].as_str().unwrap_or("");
    eprintln!(
        "{package} {version}: {} actions",
        meta["actions"].as_object().map_or(0, |o| o.len())
    );
    Ok((made, format!("{package}@{version}")))
}

fn write_draft(
    source: &str,
    api: Option<&str>,
    options: Options,
    out: &Path,
) -> Result<(), String> {
    let (made, _) = server::block_on(draft_of(source, api, options))??;
    write_files(&made, out)
}

/// Writes a draft's two files under `out`, never over one that exists,
/// and what to check.
fn write_files(made: &draft::Draft, out: &Path) -> Result<(), String> {
    let provider = out.join("providers").join(format!("{}.toml", made.name));
    let connector = out.join("connectors").join(format!("{}.toml", made.name));
    for p in [&provider, &connector] {
        if p.exists() {
            return Err(format!("{} exists; nothing was written", p.display()));
        }
    }
    write(&provider, &made.provider_toml)?;
    write(&connector, &made.connector_toml)?;
    println!("wrote {}", provider.display());
    println!("wrote {}", connector.display());
    if !made.notes.is_empty() {
        println!("\nTo check before it is used:");
        for n in &made.notes {
            println!("- {n}");
        }
    }
    Ok(())
}

/// A connector drafted from `source`, to save; its notes are printed, as
/// the server keeps them too.
fn drafted(
    source: &str,
    api: Option<&str>,
    options: Options,
) -> Result<NewProjectConnector, String> {
    let (made, address) = server::block_on(draft_of(source, api, options))??;
    Ok(NewProjectConnector {
        connector: made.connector_toml,
        provider: made.provider_toml,
        notes: made.notes,
        source: Some(address.unwrap_or_else(|| source.to_string())),
    })
}

/// A connector from the files `--connector` and `--provider` name.
fn from_files(a: &Args) -> Result<NewProjectConnector, String> {
    let read = |option: &str| -> Result<String, String> {
        let path = a
            .value(option)
            .ok_or_else(|| format!("{option} FILE is needed; see fella connectors help"))?;
        std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))
    };
    Ok(NewProjectConnector {
        connector: read("--connector")?,
        provider: read("--provider")?,
        notes: Vec::new(),
        source: a.value("--connector").map(String::from),
    })
}

fn print_saved(v: &ProjectConnector, json: bool) -> Result<(), String> {
    if json {
        return server::print_json(v);
    }
    println!("saved {}, version {}", v.name, v.version);
    print_version(v);
    if v.approved_at.is_none() {
        println!(
            "\nNo agent uses it until an admin approves version {}, with a passkey.",
            v.version
        );
    }
    Ok(())
}

fn list(server: &Server, json: bool) -> Result<(), String> {
    let all =
        server::block_on(server.client.project_connectors())?.map_err(|e| server.explain(e))?;
    if json {
        return server::print_json(&all);
    }
    if all.is_empty() {
        println!(
            "The project keeps no connectors of its own. Add one with fella connectors add DESCRIPTION."
        );
        return Ok(());
    }
    let mut rows = vec![vec![
        "NAME".to_string(),
        "TITLE".to_string(),
        "LATEST".to_string(),
        "APPROVED".to_string(),
    ]];
    for c in &all {
        rows.push(vec![
            c.name.clone(),
            c.title.clone(),
            c.latest.to_string(),
            c.approved.map_or("-".to_string(), |v| v.to_string()),
        ]);
    }
    print!("{}", ask::table(&rows));
    Ok(())
}

fn show(server: &Server, name: &str, version: Option<i32>, json: bool) -> Result<(), String> {
    let v =
        server::block_on(server.client.project_connector(name, version))?.map_err(|e| {
            match e.code() {
                Some("not_found") => {
                    format!("the project keeps no connector {name}; see fella connectors list")
                }
                _ => server.explain(e),
            }
        })?;
    if json {
        return server::print_json(&v);
    }
    println!("{} ({}), version {}", v.title, v.name, v.version);
    print_version(&v);
    Ok(())
}

/// What an admin reads before approving: who saved it, its hosts, each
/// action's level, and what the draft said to check.
fn print_version(v: &ProjectConnector) {
    println!(
        "  saved     {} by {}",
        v.created_at.format("%Y-%m-%d %H:%M UTC"),
        v.created_by
    );
    match (&v.approved_at, &v.approved_by) {
        (Some(at), Some(by)) => {
            println!("  approved  {} by {by}", at.format("%Y-%m-%d %H:%M UTC"))
        }
        _ => println!("  approved  not yet"),
    }
    println!("  digest    {}", v.digest);
    println!("  hosts     {}", v.hosts.join(", "));
    let mut rows = vec![vec![
        "ACTION".to_string(),
        "LEVEL".to_string(),
        "ASKS FIRST".to_string(),
        "OUTSIDE".to_string(),
    ]];
    for a in &v.actions {
        rows.push(vec![
            a.name.clone(),
            a.level.clone(),
            if a.public { "yes" } else { "-" }.to_string(),
            if a.outside { "yes" } else { "-" }.to_string(),
        ]);
    }
    println!();
    print!("{}", ask::table(&rows));
    if !v.notes.is_empty() {
        println!("\nTo check before it is approved:");
        for n in &v.notes {
            println!("- {n}");
        }
    }
}

/// Answers like the service on this machine until Ctrl-C.
fn run_stand_in(source: &str, api: Option<&str>, port: u16) -> Result<(), String> {
    server::block_on(async {
        let (description, _) = described(source, api).await?;
        let s = StandIn::new(&description)?;
        // This machine only: the stand-in checks no key.
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .map_err(|e| format!("127.0.0.1:{port}: {e}"))?;
        println!("a stand-in on http://127.0.0.1:{port}, answering:");
        for r in s.routes() {
            println!("  {r}");
        }
        println!("Ctrl-C ends it.");
        // Whichever ends first: the server failing, or Ctrl-C.
        tokio::select! {
            served = stand_in::serve(Arc::new(s), listener) => {
                served.map_err(|e| format!("the stand-in stopped: {e}"))
            }
            _ = tokio::signal::ctrl_c() => Ok(()),
        }
    })?
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn strings(s: &[&str]) -> Vec<String> {
        s.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn only_is_split_by_commas() {
        let a = Args::read(
            &strings(&[
                "draft",
                "desk.json",
                "--only",
                "listTickets, tickets,",
                "--name",
                "desk",
            ]),
            WITH_VALUE,
            &[],
        )
        .expect("valid arguments");
        let o = options(&a);
        assert_eq!(o.only, strings(&["listTickets", "tickets"]));
        assert_eq!(o.name.as_deref(), Some("desk"));
    }

    #[test]
    fn an_unknown_command_or_option_is_refused() {
        assert!(run(&strings(&["publish"])).is_err());
        assert!(run(&strings(&["draft", "desk.json", "--words"])).is_err());
        assert!(run(&strings(&["draft"])).is_err());
        assert!(run(&strings(&["stand-in", "desk.json", "--port", "high"])).is_err());
    }

    #[test]
    fn a_draft_is_written_and_never_overwritten() {
        let fixture = format!(
            "{}/../armory/tests/fixtures/openapi/desk.json",
            env!("CARGO_MANIFEST_DIR")
        );
        let out = std::env::temp_dir().join(format!("fella-draft-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let args = strings(&[
            "draft",
            &fixture,
            "--name",
            "desk",
            "--out",
            out.to_str().unwrap(),
        ]);
        run(&args).expect("a draft");
        let connector = std::fs::read_to_string(out.join("connectors/desk.toml")).expect("written");
        assert!(connector.contains("name = \"send_reply\""));
        assert!(out.join("providers/desk.toml").exists());
        let again = run(&args).expect_err("refused");
        assert!(again.contains("exists"), "{again}");
        std::fs::remove_dir_all(&out).expect("cleaned up");
    }
}
