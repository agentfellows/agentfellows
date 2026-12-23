//! Finding the system's server, for the commands that change what it holds
//! (ADR 0005): its address and key from the `app.env` that `fella init`
//! wrote beside `fella.toml`, or from `FELLA_URL` and `FELLA_KEY`.

use std::path::{Path, PathBuf};

use agentfellows_client::{Client, Error};

/// The server a command talks to.
pub struct Server {
    pub client: Client,
    /// Its address, such as `http://127.0.0.1:7080`, for the console's
    /// pages too, which the same server serves.
    pub url: String,
    /// The model the system was made with, `FELLA_MODEL`, for an agent
    /// whose file names none.
    pub model: Option<String>,
    /// The system's folder, to name in hints; `None` when the environment
    /// alone said where the server is.
    folder: Option<PathBuf>,
}

/// Finds the server of the system whose system file is `config`.
///
/// Each of `FELLA_URL`, `FELLA_KEY` and `FELLA_KEY_FILE` in the
/// environment takes the place of what `app.env` says, so a server on
/// another machine needs no folder at all.
pub fn find(config: &Path) -> Result<Server, String> {
    let folder = match config.parent() {
        Some(p) if p.as_os_str().is_empty() => PathBuf::from("."),
        Some(p) => p.to_path_buf(),
        None => PathBuf::from("."),
    };
    let app_env = folder.join("app.env");
    let read = std::fs::read_to_string(&app_env).ok();
    let from_file = read.as_deref().map(read_env).unwrap_or_default();
    // A value from the environment first, then from app.env.
    let lookup = |name: &str| -> Option<String> {
        std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| {
                from_file
                    .iter()
                    .find(|(n, _)| n == name)
                    .map(|(_, v)| v.clone())
            })
    };
    let no_system = || {
        format!(
            "no server to talk to: {} has no FELLA_URL. Run this in a system's folder, name its fella.toml with -c, or set FELLA_URL and FELLA_KEY",
            app_env.display()
        )
    };
    let url = lookup("FELLA_URL").ok_or_else(no_system)?;
    let key = match std::env::var("FELLA_KEY").ok().filter(|k| !k.is_empty()) {
        Some(k) => k,
        None => {
            let file = lookup("FELLA_KEY_FILE").ok_or_else(|| {
                format!(
                    "no key: set FELLA_KEY, or FELLA_KEY_FILE in {}",
                    app_env.display()
                )
            })?;
            std::fs::read_to_string(&file)
                .map_err(|e| format!("the key file {file}: {e}"))?
                .trim()
                .to_string()
        }
    };
    let client = Client::new(&url, &key).map_err(|e| e.to_string())?;
    let model = lookup("FELLA_MODEL");
    // The folder is worth naming in hints only when it holds a system.
    let folder = read.is_some().then_some(folder);
    Ok(Server {
        client,
        url: url.trim_end_matches('/').to_string(),
        model,
        folder,
    })
}

/// The `NAME=value` lines of an env file, leaving out comments and blank
/// lines. A value may be in double quotes.
fn read_env(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(n, v)| {
            let v = v.trim();
            let v = v
                .strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(v);
            (n.trim().to_string(), v.to_string())
        })
        .collect()
}

impl Server {
    /// A console page's address, such as `/tools`.
    pub fn page(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }

    /// An error said so the person knows what to do next. A refusal the
    /// command understands better is caught before it gets here.
    pub fn explain(&self, e: Error) -> String {
        match &e {
            Error::Transport(why) => {
                let status = match &self.folder {
                    Some(f) => format!("fella status -c {}", f.join("fella.toml").display()),
                    None => "fella status".to_string(),
                };
                format!(
                    "the server at {} did not answer ({why}); is the system up? See {status}",
                    self.url
                )
            }
            Error::Api { code, .. } if code == "unauthenticated" => format!(
                "the server refused the key; check FELLA_KEY, or the key file app.env names ({e})"
            ),
            Error::Api { code, .. } if code == "forbidden" => {
                format!(
                    "the key may not do this; a key with more scopes is made on the console's API keys page ({e})"
                )
            }
            _ => e.to_string(),
        }
    }
}

/// Runs `work` to its end on a runtime of its own: the client is
/// asynchronous, these commands are not.
pub fn block_on<T>(work: impl std::future::Future<Output = T>) -> Result<T, String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    Ok(runtime.block_on(work))
}

/// Prints `value` as indented JSON, for `--json`.
pub fn print_json(value: &impl serde::Serialize) -> Result<(), String> {
    println!(
        "{}",
        serde_json::to_string_pretty(value).map_err(|e| e.to_string())?
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_app_env_as_init_writes_it() {
        let text = "# What an application needs to use this system.\nFELLA_URL=http://127.0.0.1:7081\nFELLA_KEY_FILE=/home/a/my-desk/key\nFELLA_MODEL=\"qwen3.5:9b\"\n";
        let env = read_env(text);
        assert_eq!(env[0], ("FELLA_URL".into(), "http://127.0.0.1:7081".into()));
        assert_eq!(env[1].1, "/home/a/my-desk/key");
        assert_eq!(env[2].1, "qwen3.5:9b");
    }
}
