//! `fella connectors`: connectors, the services agents act on through the
//! broker. `draft` writes a connector from a service's API description,
//! and `stand-in` answers like the service from the same description
//! (control-plane RFC 0059), each with armory's library. Neither needs a
//! server.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use agent_armory::draft::{self, Options};
use agent_armory::stand_in::{self, StandIn};

use crate::args::Args;
use crate::server;

pub const HELP: &str = "fella connectors: connectors, the services agents act on

usage:
  fella connectors draft DESCRIPTION [--name NAME] [--category CATEGORY]
                         [--only ID_OR_TAG,...] [--base https://...] [--out DIR]
                                a connector and its provider from an OpenAPI 3
                                description, a JSON file or an https address
  fella connectors stand-in DESCRIPTION [--port N]
                                a local server answering like the service, from
                                the same description, until Ctrl-C

draft writes DIR/providers/NAME.toml and DIR/connectors/NAME.toml (DIR is .
unless given), never over a file that exists, and lists what a person checks
before the connector is used.

stand-in listens on 127.0.0.1 only (port 8790 unless given). It answers each
operation with its example, or one made from its schema, accepts any key and
checks only the request's shape. Point a connection at it with its connector's
base setting, `api` in a drafted connector: http://127.0.0.1:PORT.

Neither needs a server.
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
];

pub fn run(args: &[String]) -> Result<(), String> {
    let a = Args::read(args, WITH_VALUE, &[])?;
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
