//! The model a new system's agents use: a provider's, with the person's own
//! API key, as nothing has to be downloaded for it. A local model through
//! Ollama is for who asks for one, with `--model`.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::ask;
use crate::config::Config;
use crate::keystore;
use crate::paint::good;

/// Where Ollama answers on this machine.
const OLLAMA: &str = "http://127.0.0.1:11434";

/// The variable agent-workspace reads the key from.
pub const KEY: &str = "AW_UPSTREAM_API_KEY";

/// What stands where the key goes until a person puts theirs there.
pub const NO_KEY: &str = "put-your-api-key-here";

/// A company whose models take Anthropic's Messages API.
struct Provider {
    /// How the names of its models start.
    models: &'static str,
    url: &'static str,
    /// The model used unless another is named.
    offered: &'static str,
}

const ANTHROPIC: Provider = Provider {
    models: "claude-",
    url: "https://api.anthropic.com",
    offered: "claude-sonnet-5-5",
};

const DEEPSEEK: Provider = Provider {
    models: "deepseek-",
    url: "https://api.deepseek.com/anthropic",
    offered: "deepseek-flash",
};

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub name: String,
    /// The address of what serves it.
    pub url: String,
    pub key: String,
    /// The service the key is under in the system's store; with none, it is
    /// in agent-workspace's own file.
    pub kept: Option<String>,
}

impl Model {
    pub fn ollama(name: &str) -> Model {
        Model {
            name: name.into(),
            url: OLLAMA.into(),
            // Ollama reads no key, but agent-workspace wants one.
            key: "ollama".into(),
            kept: None,
        }
    }

    pub fn is_local(&self) -> bool {
        self.url == OLLAMA
    }
}

impl Provider {
    fn model(&self, name: Option<&str>, key: String) -> Model {
        Model {
            name: name.unwrap_or(self.offered).into(),
            url: self.url.into(),
            key,
            kept: None,
        }
    }
}

/// The model a new system uses. A person is asked for their provider's key;
/// an Anthropic key says whose it is, and for any other the provider's
/// address and model are asked too.
pub fn choose(named: Option<&str>) -> Result<Model, String> {
    let provider = match named {
        Some(name) if name.starts_with(ANTHROPIC.models) => Some(ANTHROPIC),
        Some(name) if name.starts_with(DEEPSEEK.models) => Some(DEEPSEEK),
        Some(name) => return Ok(Model::ollama(name)),
        None => None,
    };
    let key = if ask::in_terminal() { ask_key()? } else { None };
    let model = match (key, provider) {
        // The key is still to come: which model it is for can be changed too.
        (None, provider) => provider
            .unwrap_or(ANTHROPIC)
            .model(named, NO_KEY.to_string()),
        (Some(key), Some(provider)) => provider.model(named, key),
        (Some(key), None) if key.starts_with("sk-ant-") => ANTHROPIC.model(None, key),
        // A key must not be sent to a company it is not from, so its owner
        // says whose it is.
        (Some(key), None) => ask_provider(key)?,
    };
    if model.key != NO_KEY {
        println!("  {} Agents will use {}", good(), model.name);
    }
    Ok(model)
}

/// The key a person pastes, or nothing when they leave it for later.
fn ask_key() -> Result<Option<String>, String> {
    let place = if keystore::available() {
        keystore::name()
    } else {
        "a file only you can read"
    };
    ask::heading(
        "Your model provider's API key",
        &[
            "Agents think with a model from a provider, such as Anthropic, on your account.",
            &format!("The key is saved in {place}, and agents never see it."),
            "It stays hidden as you paste. Press Enter to add it later.",
        ],
    );
    loop {
        let key = ask::secret("  ")?;
        if key.is_empty() {
            return Ok(None);
        }
        if plain(&key) {
            return Ok(Some(key));
        }
        println!("  A key has no spaces or quotes. Try again.");
    }
}

fn ask_provider(key: String) -> Result<Model, String> {
    ask::heading(
        "Where does your provider answer?",
        &[
            &format!(
                "The address of its Anthropic-compatible API, such as {}",
                DEEPSEEK.url
            ),
            "OpenAI's and Google's own APIs work differently, and cannot be used yet.",
        ],
    );
    let url = until(address)?;
    let offered = (url == DEEPSEEK.url).then_some(DEEPSEEK.offered);
    let help = match offered {
        Some(model) => format!("Press Enter for {model}, or type another."),
        None => "Its name, as your provider writes it.".to_string(),
    };
    ask::heading("Which model should agents use?", &[&help]);
    let name = until(|typed| match offered {
        Some(model) if typed.is_empty() => Ok(model.to_string()),
        _ if plain(typed) => Ok(typed.to_string()),
        _ => Err("Type the model's name.".into()),
    })?;
    Ok(Model {
        name,
        url,
        key,
        kept: None,
    })
}

/// Asks for a line until `read` takes it, saying each time why it did not.
fn until(read: impl Fn(&str) -> Result<String, String>) -> Result<String, String> {
    loop {
        match read(&ask::line("  ")?) {
            Ok(answer) => return Ok(answer),
            Err(why) => println!("  {why}"),
        }
    }
}

/// Only `https`, as the key goes there with every call, or this machine.
fn address(typed: &str) -> Result<String, String> {
    let rest = typed
        .strip_prefix("https://")
        .or(typed.strip_prefix("http://127.0.0.1:"))
        .or(typed.strip_prefix("http://localhost:"));
    match rest {
        Some(rest) if plain(rest) => Ok(typed.trim_end_matches('/').into()),
        _ => Err("Type an address that starts with https://".into()),
    }
}

/// `fella key`: a new key for the system's model provider, kept where the
/// system file says: in the system's store, or in the process's own file.
pub fn change_key(config: &Config) -> Result<(), String> {
    if !ask::in_terminal() {
        return Err("fella key asks for the key, so it needs a terminal".into());
    }
    let place = Place::of(config)?;
    let where_ = match place {
        Place::Store(_) => keystore::name(),
        Place::File(_) => "a file only you can read",
    };
    ask::heading(
        "Your model provider's API key",
        &[
            &format!("It is saved in {where_}, and agents never see it."),
            "It stays hidden as you paste.",
        ],
    );
    let key = ask::secret("  ")?;
    if !plain(&key) {
        return Err("a key has no spaces or quotes, so nothing was changed".into());
    }
    match place {
        Place::Store(service) => keystore::save(service, KEY, &key)?,
        Place::File(file) => replace_line(&file, &key)?,
    }
    println!(
        "  {} Saved. A system that is running uses it after  {}",
        good(),
        crate::begin::command(config, "restart")
    );
    Ok(())
}

/// Takes the key out of the system's store, for a system about to be
/// deleted. One in a file goes with its folder.
pub fn forget_key(config: &Config) -> Result<(), String> {
    match Place::of(config)? {
        Place::Store(service) => {
            keystore::forget(service, KEY);
            println!("The key is no longer in {}.", keystore::name());
        }
        Place::File(file) => println!(
            "The key is in {}, which goes with its folder.",
            file.display()
        ),
    }
    Ok(())
}

/// Where a system that is already there keeps its provider's key.
enum Place<'a> {
    Store(&'a str),
    File(PathBuf),
}

impl Place<'_> {
    fn of(config: &Config) -> Result<Place<'_>, String> {
        for p in &config.processes {
            if let Some((_, service)) = p.secrets.iter().find(|(name, _)| name == KEY) {
                return Ok(Place::Store(service));
            }
            if p.env.iter().any(|(name, _)| name == KEY) {
                return Ok(Place::File(config.path.with_file_name("env").join(&p.name)));
            }
        }
        Err(format!("no process of this system reads {KEY}"))
    }
}

/// Writes the file again beside itself, then over it in one step, so it is
/// never half written.
fn replace_line(file: &Path, key: &str) -> Result<(), String> {
    let bad = |e: std::io::Error| format!("{}: {e}", file.display());
    let mut text = String::new();
    for line in std::fs::read_to_string(file).map_err(bad)?.lines() {
        if line.starts_with(&format!("{KEY}=")) {
            text += &format!("{KEY}={key}\n");
        } else {
            text += &format!("{line}\n");
        }
    }
    let new = file.with_extension("new");
    let _ = std::fs::remove_file(&new);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&new)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .map_err(bad)?;
    std::fs::rename(&new, file).map_err(bad)
}

/// Whether `text` can be written into quoted TOML and env lines as it is.
pub fn plain(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_graphic() && !matches!(c, '"' | '\'' | '\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    // Tests have no terminal, so no question is asked.
    #[test]
    fn a_models_name_says_who_serves_it() {
        let of = |name| choose(name).unwrap();
        assert_eq!(of(Some("qwen2.5:7b")), Model::ollama("qwen2.5:7b"));
        assert_eq!(of(None), ANTHROPIC.model(None, NO_KEY.into()));
        assert_eq!(of(Some("deepseek-flash")).url, DEEPSEEK.url);
        assert!(!of(None).is_local());
    }

    #[test]
    fn a_key_goes_only_to_a_safe_address() {
        assert_eq!(address("https://a.example/").unwrap(), "https://a.example");
        assert!(address("http://127.0.0.1:8080").is_ok());
        for bad in [
            "",
            "http://a.example",
            "a.example",
            "https://",
            "https://a\"b",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_new_key_changes_its_line_alone() {
        let file = std::env::temp_dir().join(format!("fella-key-{}", std::process::id()));
        std::fs::write(&file, "# Keys\nAW_API_KEY=a\nAW_UPSTREAM_API_KEY=old\n").unwrap();
        replace_line(&file, "new").unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text, "# Keys\nAW_API_KEY=a\nAW_UPSTREAM_API_KEY=new\n");
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn a_key_with_a_space_or_quote_is_not_one() {
        assert!(plain("sk-ant-api03_A-b"));
        assert!(!plain("") && !plain("a b") && !plain("a\"b"));
    }
}
