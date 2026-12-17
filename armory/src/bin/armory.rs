//! `armory`: the catalogue's tools for the people who write connectors.
//!
//! ```text
//! armory draft <API description: a file or an https address>
//!     [--name NAME] [--category CATEGORY] [--only ID_OR_TAG,...]
//!     [--base https://...] [--out DIR]
//! ```
//!
//! `draft` writes `DIR/providers/NAME.toml` and `DIR/connectors/NAME.toml`
//! (DIR is `.` unless given), and prints what a person should check. It
//! never overwrites a file.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use agent_armory::draft::{self, Options};

/// The most bytes of an API description read from an address.
const MAX_DESCRIPTION_BYTES: usize = 32 << 20;

const USAGE: &str = "usage: armory draft <API description: a file or an https address> \
[--name NAME] [--category CATEGORY] [--only ID_OR_TAG,...] [--base https://...] [--out DIR]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("draft") => run_draft(&args[1..]),
        _ => Err(USAGE.to_string()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("armory: {why}");
            ExitCode::FAILURE
        }
    }
}

/// What `draft`'s arguments say.
struct DraftArgs {
    source: String,
    options: Options,
    out: PathBuf,
}

fn parse_draft(args: &[String]) -> Result<DraftArgs, String> {
    let mut source = None;
    let mut options = Options::default();
    let mut out = PathBuf::from(".");
    let mut rest = args.iter();
    while let Some(a) = rest.next() {
        // Each flag takes the next argument as its value.
        let mut value = || {
            rest.next()
                .cloned()
                .ok_or_else(|| format!("{a} needs a value"))
        };
        match a.as_str() {
            "--name" => options.name = Some(value()?),
            "--category" => options.category = Some(value()?),
            "--base" => options.base = Some(value()?),
            "--out" => out = PathBuf::from(value()?),
            "--only" => options.only.extend(
                value()?
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from),
            ),
            flag if flag.starts_with("--") => return Err(format!("unknown {flag}\n{USAGE}")),
            _ if source.is_none() => source = Some(a.clone()),
            _ => return Err(USAGE.to_string()),
        }
    }
    Ok(DraftArgs {
        source: source.ok_or(USAGE)?,
        options,
        out,
    })
}

fn run_draft(args: &[String]) -> Result<(), String> {
    let args = parse_draft(args)?;
    // One thread is enough: the draft reads one description and runs each
    // action once against its example.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| format!("cannot start: {e}"))?;
    let made = runtime.block_on(async {
        let text = read_source(&args.source).await?;
        let description: serde_json::Value = serde_json::from_str(&text).map_err(|e| {
            format!(
                "the description is not JSON ({e}); one in YAML is converted first, \
                 such as with `yq -o json`"
            )
        })?;
        draft::draft(&description, &args.options).await
    })?;

    let provider_path = args
        .out
        .join("providers")
        .join(format!("{}.toml", made.name));
    let connector_path = args
        .out
        .join("connectors")
        .join(format!("{}.toml", made.name));
    for p in [&provider_path, &connector_path] {
        if p.exists() {
            return Err(format!("{} exists; nothing was written", p.display()));
        }
    }
    write(&provider_path, &made.provider_toml)?;
    write(&connector_path, &made.connector_toml)?;
    println!("wrote {}", provider_path.display());
    println!("wrote {}", connector_path.display());
    if !made.notes.is_empty() {
        println!("\nTo check before it joins the catalogue:");
        for n in &made.notes {
            println!("- {n}");
        }
    }
    Ok(())
}

async fn read_source(source: &str) -> Result<String, String> {
    if !source.starts_with("https://") {
        return std::fs::read_to_string(source).map_err(|e| format!("{source}: {e}"));
    }
    let reply = reqwest::get(source)
        .await
        .map_err(|e| format!("{source}: {e}"))?;
    if !reply.status().is_success() {
        return Err(format!("{source}: {}", reply.status()));
    }
    let bytes = reply.bytes().await.map_err(|e| format!("{source}: {e}"))?;
    if bytes.len() > MAX_DESCRIPTION_BYTES {
        return Err(format!("{source}: more than {MAX_DESCRIPTION_BYTES} bytes"));
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| format!("{source}: not text"))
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

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| w.to_string()).collect()
    }

    #[test]
    fn flags_are_read() {
        let a = parse_draft(&strings(&[
            "desk.json",
            "--name",
            "desk",
            "--only",
            "listTickets, tickets",
            "--out",
            "catalog",
        ]))
        .expect("valid arguments");
        assert_eq!(a.source, "desk.json");
        assert_eq!(a.options.name.as_deref(), Some("desk"));
        assert_eq!(a.options.only, strings(&["listTickets", "tickets"]));
        assert_eq!(a.out, PathBuf::from("catalog"));
    }

    #[test]
    fn a_missing_value_or_unknown_flag_is_refused() {
        assert!(parse_draft(&strings(&["desk.json", "--name"])).is_err());
        assert!(parse_draft(&strings(&["desk.json", "--words"])).is_err());
        assert!(parse_draft(&strings(&[])).is_err());
    }
}
