//! `fella connectors`: connectors, the services agents act on through the
//! broker. `draft` writes a connector from a service's API description,
//! and `stand-in` answers like the service from the same description
//! (control-plane RFC 0059), each with armory's library and no server.
//! `add`, `update`, `list` and `show` keep the project's own connectors
//! through the server (RFC 0070): drafted here, saved there, approved by
//! an admin.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_armory::draft::{self, Options};
use agent_armory::stand_in::{self, StandIn};

use agentfellows_client::{NewProjectConnector, ProjectConnector};

use crate::args::Args;
use crate::ask;
use crate::server::{self, Server};

pub const HELP: &str = "fella connectors: connectors, the services agents act on

usage:
  fella connectors draft DESCRIPTION [--name NAME] [--category CATEGORY]
                         [--only ID_OR_TAG,...] [--base https://...] [--out DIR]
                                a connector and its provider from an OpenAPI 3
                                description, a JSON file or an https address
  fella connectors stand-in DESCRIPTION [--port N]
                                a local server answering like the service, from
                                the same description, until Ctrl-C

the project's own connectors, through its server:
  fella connectors add DESCRIPTION [--name NAME] [--only ...] [--base ...]
                                drafted from a description and saved, version 1
  fella connectors add --connector FILE --provider FILE
                                saved from files, such as an edited draft
  fella connectors update NAME --connector FILE --provider FILE
                                a new version, which waits for an admin
  fella connectors list
  fella connectors show NAME [--version N]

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
        "draft" => {
            let [source] = rest else {
                return Err(
                    "usage: fella connectors draft DESCRIPTION; see fella connectors help".into(),
                );
            };
            let out = PathBuf::from(a.value("--out").unwrap_or("."));
            write_draft(source, options(&a), &out)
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
            run_stand_in(source, port)
        }
        "add" => {
            let new = match rest {
                [source] => drafted(source, options(&a))?,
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

fn write_draft(source: &str, options: Options, out: &Path) -> Result<(), String> {
    let made = server::block_on(async {
        let description = draft::read_description(source).await?;
        draft::draft(&description, &options).await
    })??;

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
fn drafted(source: &str, options: Options) -> Result<NewProjectConnector, String> {
    let made = server::block_on(async {
        let description = draft::read_description(source).await?;
        draft::draft(&description, &options).await
    })??;
    Ok(NewProjectConnector {
        connector: made.connector_toml,
        provider: made.provider_toml,
        notes: made.notes,
        source: Some(source.to_string()),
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
fn run_stand_in(source: &str, port: u16) -> Result<(), String> {
    server::block_on(async {
        let description = draft::read_description(source).await?;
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
