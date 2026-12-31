//! The model a new system's agents use: a provider's, with the person's own
//! API key, as nothing has to be downloaded for it. A local model through
//! Ollama is for who asks for one, with `--model`.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use crate::ask;
use crate::config::Config;
use crate::keystore;
use crate::paint::{bad, good, note};

/// Where Ollama answers on this machine.
const OLLAMA: &str = "http://127.0.0.1:11434";

/// The variable agent-workspace reads the key from.
pub const KEY: &str = "AW_UPSTREAM_API_KEY";

/// What stands where the key goes until a person puts theirs there.
pub const NO_KEY: &str = "put-your-api-key-here";

/// A company whose models take Anthropic's Messages API.
#[derive(Clone, Copy)]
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
    /// The service a provider's key is under in the system's store. A local
    /// model has none.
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
    let mut tried = false;
    loop {
        let key = if ask::in_terminal() {
            ask_key(&mut tried)?
        } else {
            None
        };
        let model = of_key(named, provider, key)?;
        if model.key == NO_KEY || accepted(&model)? {
            return Ok(model);
        }
    }
}

fn of_key(
    named: Option<&str>,
    provider: Option<Provider>,
    key: Option<String>,
) -> Result<Model, String> {
    Ok(match (key, provider) {
        // The key is still to come: which model it is for can be changed too.
        (None, provider) => provider
            .unwrap_or(ANTHROPIC)
            .model(named, NO_KEY.to_string()),
        (Some(key), Some(provider)) => provider.model(named, key),
        (Some(key), None) if key.starts_with("sk-ant-") => ANTHROPIC.model(None, key),
        // A key must not be sent to a company it is not from, so its owner
        // says whose it is.
        (Some(key), None) => ask_provider(key)?,
    })
}

/// Tries the key with the provider, so a wrong one is found now and not in
/// an agent's first run. Whether to go on with it.
fn accepted(model: &Model) -> Result<bool, String> {
    println!("  Trying it with your provider...");
    match try_key(model) {
        Tried::Works => {
            println!("  {} It works. Agents will use {}", good(), model.name);
            Ok(true)
        }
        Tried::Refused(why) => {
            println!("  {} Your provider did not accept this key: {why}", bad());
            Ok(false)
        }
        // Such as an account with no credit, or a model it does not have.
        Tried::Problem(why) => {
            println!("  {} Your provider answered: {why}", note());
            ask::yes_unless_no("Go on with this key?")
        }
        Tried::NoAnswer => {
            println!(
                "  {} Your provider could not be reached, so the key is not checked.",
                note()
            );
            Ok(true)
        }
    }
}

enum Tried {
    Works,
    Refused(String),
    Problem(String),
    NoAnswer,
}

/// Asks the model for one word, the smallest call there is, as
/// agent-workspace would. With `curl`, given the key through its input: its
/// arguments show in the list of running programs.
fn try_key(model: &Model) -> Tried {
    // Each value is `plain`, so it needs no escapes between quotes.
    let call = format!(
        r#"url = "{}/v1/messages"
header = "x-api-key: {}"
header = "anthropic-version: 2023-06-01"
header = "content-type: application/json"
data = "{{\"model\":\"{}\",\"max_tokens\":1,\"messages\":[{{\"role\":\"user\",\"content\":\"Hi\"}}]}}"
silent
max-time = 30
write-out = "\n%{{http_code}}"
"#,
        model.url, model.key, model.name
    );
    let answer = Command::new("curl")
        .args(["--config", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .and_then(|mut curl| {
            if let Some(mut stdin) = curl.stdin.take() {
                stdin.write_all(call.as_bytes())?;
            }
            curl.wait_with_output()
        });
    let Ok(answer) = answer else {
        return Tried::NoAnswer;
    };
    let answer = String::from_utf8_lossy(&answer.stdout);
    let (body, status) = answer.rsplit_once('\n').unwrap_or(("", "000"));
    match status.trim() {
        "200" => Tried::Works,
        "000" => Tried::NoAnswer,
        "401" | "403" => Tried::Refused(reason(body, status)),
        _ => Tried::Problem(reason(body, status)),
    }
}

/// What a provider's error says, on one line, or its status.
fn reason(body: &str, status: &str) -> String {
    let said = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|b| Some(b["error"]["message"].as_str()?.to_string()));
    match said {
        Some(said) => said.chars().filter(|c| !c.is_control()).take(200).collect(),
        None => format!("status {status}"),
    }
}

/// The key a person pastes, or nothing when they leave it for later. One
/// already in the environment is used without a question, once: `tried` says
/// it was, and the provider refused it.
fn ask_key(tried: &mut bool) -> Result<Option<String>, String> {
    // Set where fella was started, it is the person's own choice of place.
    if let Ok(key) = std::env::var(KEY)
        && !*tried
        && plain(&key)
    {
        *tried = true;
        println!("  {} Your API key is set in {KEY}", good());
        return Ok(Some(key));
    }
    let store = keystore::available();
    let place = if store {
        format!(
            "The key is saved in {}, and agents never see it.",
            keystore::name()
        )
    } else {
        format!(
            "This computer has no keyring, so the key is not saved: set {KEY} for later starts."
        )
    };
    let later = if store {
        format!(
            "No key yet? Press Enter, and add it later with:  {} key",
            crate::begin::program()
        )
    } else {
        "No key yet? Press Enter.".to_string()
    };
    ask::heading(
        "Your model provider's API key",
        &[
            "Agents think with a model from a provider, such as Anthropic, on your account.",
            &place,
            "It stays hidden as you paste.",
            &later,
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

/// `fella key`: a new key for the system's model provider, kept in the
/// system's own store. A system made before 0.6.3 has it in a file: it is
/// moved out of there.
pub fn change_key(config: &Config) -> Result<(), String> {
    if !ask::in_terminal() {
        return Err("fella key asks for the key, so it needs a terminal".into());
    }
    let restart = crate::begin::command(config, "restart");
    if !keystore::available() {
        return Err(format!(
            "this computer has no keyring to keep a key in, and fella writes none to a file.\nSet it where you start the system instead:  export {KEY}=YOUR-KEY"
        ));
    }
    ask::heading(
        "Your model provider's API key",
        &[
            &format!(
                "It is saved in {}, and agents never see it.",
                keystore::name()
            ),
            "It stays hidden as you paste.",
        ],
    );
    let key = ask::secret("  ")?;
    if !plain(&key) {
        return Err("a key has no spaces or quotes, so nothing was changed".into());
    }
    match kept(config) {
        Some(service) => keystore::save(service, KEY, &key)?,
        None => move_out_of_file(config, &key)?,
    }
    println!(
        "  {} Saved. A system that is running uses it after  {restart}",
        good()
    );
    Ok(())
}

/// Takes the key out of the system's store, for a system about to be deleted.
pub fn forget_key(config: &Config) -> Result<(), String> {
    match kept(config) {
        Some(service) => {
            keystore::forget(service, KEY);
            println!("The key is no longer in {}.", keystore::name());
        }
        None => println!("This system keeps no key in {}.", keystore::name()),
    }
    Ok(())
}

/// The service a system's key is kept under.
fn kept(config: &Config) -> Option<&str> {
    let mut secrets = config.processes.iter().flat_map(|p| &p.secrets);
    let (_, service) = secrets.find(|(name, _)| name == KEY)?;
    Some(service)
}

/// Keeps the key in the store, names it in the system file, and takes the
/// old one out of its process's file.
fn move_out_of_file(config: &Config, key: &str) -> Result<(), String> {
    let process = config
        .processes
        .iter()
        .find(|p| p.env.iter().any(|(name, _)| name == KEY))
        .ok_or(format!("no process of this system reads {KEY}"))?;
    let system = std::fs::read_to_string(&config.path).map_err(|e| e.to_string())?;
    let named = format!("name = \"{}\"\n", process.name);
    if system.matches(&named).count() != 1 {
        return Err(format!(
            "{} is not as `fella init` wrote it",
            config.path.display()
        ));
    }
    let service = crate::init::service(&config.name)?;
    keystore::save(&service, KEY, key)?;
    let system = system.replace(&named, &format!("{named}{}", secrets_line(&service)));
    rewrite(&config.path, &system)?;
    let file = config.path.with_file_name("env").join(&process.name);
    let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    rewrite(&file, &without_key(&text))
}

/// The line of a process in the system file that names its key.
pub fn secrets_line(service: &str) -> String {
    format!(
        "# Your provider's API key: from the variable {KEY} if it is set\n# where fella starts, else from {}. `fella key` changes it.\nsecrets = {{ {KEY} = \"{service}\" }}\n",
        keystore::name()
    )
}

fn without_key(text: &str) -> String {
    text.lines()
        .filter(|l| {
            !l.starts_with(&format!("{KEY}=")) && *l != "# The key to the model's provider."
        })
        .map(|l| format!("{l}\n"))
        .collect()
}

/// Writes a file again beside itself, then over it in one step, so it is
/// never half written. Only its owner may read it.
fn rewrite(file: &Path, text: &str) -> Result<(), String> {
    let bad = |e: std::io::Error| format!("{}: {e}", file.display());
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
    fn a_providers_error_is_said_in_its_own_words() {
        let body = r#"{"type":"error","error":{"type":"x","message":"invalid\nx-api-key"}}"#;
        assert_eq!(reason(body, "401"), "invalidx-api-key");
        assert_eq!(reason("<html>", "502"), "status 502");
    }

    #[test]
    fn a_key_taken_out_of_a_file_leaves_the_rest() {
        let text =
            "# Keys\nAW_API_KEY=a\n# The key to the model's provider.\nAW_UPSTREAM_API_KEY=old\n";
        assert_eq!(without_key(text), "# Keys\nAW_API_KEY=a\n");
    }

    #[test]
    fn a_key_with_a_space_or_quote_is_not_one() {
        assert!(plain("sk-ant-api03_A-b"));
        assert!(!plain("") && !plain("a b") && !plain("a\"b"));
    }
}
