//! The model a new system's agents use: a provider's, with the person's own
//! API key, as nothing has to be downloaded for it. A local model through
//! Ollama is for who asks for one, with `--model`.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use serde::Deserialize;

use crate::ask;
use crate::config::Config;
use crate::keystore;
use crate::paint::{bad, good, note};
use crate::pick::{self, Item, Picked};

/// Where Ollama answers on this machine.
const OLLAMA: &str = "http://127.0.0.1:11434";

/// The variable agent-workspace reads the key from.
pub const KEY: &str = "AW_UPSTREAM_API_KEY";

/// What stands where the key goes until a person puts theirs there.
pub const NO_KEY: &str = "put-your-api-key-here";

/// A company whose models take Anthropic's Messages format, with the key in
/// the `x-api-key` header, as agent-workspace sends it.
#[derive(Debug)]
struct Provider {
    name: &'static str,
    url: &'static str,
    /// Where a person makes a key.
    keys: &'static str,
    /// Its models in `models.json`.
    list: &'static str,
}

const ANTHROPIC: Provider = Provider {
    name: "Anthropic",
    url: "https://api.anthropic.com",
    keys: "https://platform.claude.com/settings/keys",
    list: "anthropic",
};

const DEEPSEEK: Provider = Provider {
    name: "DeepSeek",
    url: "https://api.deepseek.com/anthropic",
    keys: "https://platform.deepseek.com/api_keys",
    list: "deepseek",
};

/// The providers offered, in order.
const PROVIDERS: [&Provider; 5] = [
    &ANTHROPIC,
    &DEEPSEEK,
    &Provider {
        name: "Moonshot AI (Kimi)",
        url: "https://api.moonshot.ai/anthropic",
        keys: "https://platform.kimi.ai/console/api-keys",
        list: "moonshotai",
    },
    &Provider {
        name: "MiniMax",
        url: "https://api.minimax.io/anthropic",
        keys: "https://platform.minimax.io/console/keys",
        list: "minimax",
    },
    &Provider {
        name: "OpenRouter",
        url: "https://openrouter.ai/api",
        keys: "https://openrouter.ai/settings/keys",
        list: "openrouter",
    },
];

/// Each provider's models, the one to offer first at the top, written by
/// `scripts/update-models.py`.
const MODELS: &str = include_str!("models.json");

/// A model in the list, with its price in dollars for a million tokens.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Listed {
    pub id: String,
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Model {
    pub name: String,
    /// Who serves it, as people call them.
    pub provider: String,
    /// The provider's models, to choose from later.
    pub listed: Vec<Listed>,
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
            provider: "Ollama".into(),
            listed: Vec::new(),
            url: OLLAMA.into(),
            // Ollama reads no key, but agent-workspace wants one.
            key: "ollama".into(),
            kept: None,
        }
    }

    pub fn is_local(&self) -> bool {
        self.url == OLLAMA
    }

    /// The models a new agent can choose from, this one first.
    pub fn offered(&self) -> Vec<&str> {
        let others = self.listed.iter().map(|m| m.id.as_str());
        std::iter::once(self.name.as_str())
            .chain(others.filter(|id| *id != self.name))
            .collect()
    }

    /// The prices agent-workspace needs so that a budget counts what a model
    /// costs: a model it has no price for counts as the dearest there is.
    /// Its own table has DeepSeek's, which double at busy hours.
    pub fn prices(&self) -> &[Listed] {
        if self.url == DEEPSEEK.url {
            &[]
        } else {
            &self.listed
        }
    }
}

impl Provider {
    fn models(&self) -> Vec<Listed> {
        // A test reads the whole file, so it is never wrong here.
        serde_json::from_str::<serde_json::Value>(MODELS)
            .ok()
            .and_then(|all| serde_json::from_value(all[self.list].clone()).ok())
            .unwrap_or_default()
    }

    /// Its model called `name`, or the first it offers.
    fn model(&self, name: Option<&str>) -> Model {
        let listed = self.models();
        Model {
            name: name.unwrap_or(&listed[0].id).into(),
            provider: self.name.into(),
            url: self.url.into(),
            key: NO_KEY.into(),
            kept: None,
            listed,
        }
    }
}

/// The model a new system uses. A person chooses a provider and one of its
/// models, then gives their key. With `--model`, its name says whose it is.
pub fn choose(named: Option<&str>) -> Result<Model, String> {
    let named = match named {
        Some(name) if name.starts_with("claude-") => Some(ANTHROPIC.model(Some(name))),
        Some(name) if name.starts_with("deepseek-") => Some(DEEPSEEK.model(Some(name))),
        Some(name) => return Ok(Model::ollama(name)),
        None => None,
    };
    if !ask::in_terminal() {
        return Ok(named.unwrap_or_else(|| ANTHROPIC.model(None)));
    }
    let mut tried = false;
    loop {
        let mut model = match &named {
            Some(model) => model.clone(),
            None => ask_model()?,
        };
        loop {
            match ask_key(&model, &mut tried)? {
                Some(key) => model.key = key,
                None => return Ok(model),
            }
            match accepted(&model)? {
                Answer::GoOn => return Ok(model),
                Answer::OtherKey => {}
                Answer::OtherModel => break,
            }
        }
    }
}

/// What a person does after a key was tried.
enum Answer {
    GoOn,
    OtherKey,
    /// Back to the first question.
    OtherModel,
}

/// Tries the key with the provider, so a wrong one is found now and not in
/// an agent's first run.
fn accepted(model: &Model) -> Result<Answer, String> {
    println!("  Trying it with {}...", model.provider);
    match try_key(model) {
        Tried::Works => {
            println!("  {} It works. Agents will use {}", good(), model.name);
            Ok(Answer::GoOn)
        }
        Tried::Refused(why) => {
            println!(
                "  {} {} did not accept this key: {why}",
                bad(),
                model.provider
            );
            Ok(Answer::OtherKey)
        }
        // Such as an account with no credit, or a model it does not have.
        Tried::Problem(why) => {
            println!("  {} {} answered: {why}", note(), model.provider);
            Ok(if ask::yes_unless_no("Go on with this model and key?")? {
                Answer::GoOn
            } else {
                Answer::OtherModel
            })
        }
        Tried::NoAnswer => {
            println!(
                "  {} {} could not be reached, so the key is not checked.",
                note(),
                model.provider
            );
            Ok(Answer::GoOn)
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
fn ask_key(model: &Model, tried: &mut bool) -> Result<Option<String>, String> {
    // Set where fella was started, it is the person's own choice of place.
    if let Ok(key) = std::env::var(KEY)
        && !*tried
        && plain(&key)
        && !of_another(&key, model)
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
    let provider = PROVIDERS.iter().find(|p| p.url == model.url);
    let make = match provider {
        Some(provider) => format!("Make one at {}", provider.keys),
        None => "Your provider's website has it.".to_string(),
    };
    ask::heading(
        &format!("Paste your {} API key", model.provider),
        &[&make, &place, "It stays hidden as you paste.", &later],
    );
    loop {
        let key = ask::secret("  ")?;
        if key.is_empty() {
            return Ok(None);
        }
        if of_another(&key, model) {
            println!(
                "  That key is Anthropic's, so it was not sent. Paste one from {}.",
                model.provider
            );
        } else if plain(&key) {
            return Ok(Some(key));
        } else {
            println!("  A key has no spaces or quotes. Try again.");
        }
    }
}

/// Whether a key is Anthropic's and the model another listed provider's: a
/// key must not be sent to a company it is not from.
fn of_another(key: &str, model: &Model) -> bool {
    key.starts_with("sk-ant-")
        && model.url != ANTHROPIC.url
        && PROVIDERS.iter().any(|p| p.url == model.url)
}

/// Asks for a provider, then for one of its models.
fn ask_model() -> Result<Model, String> {
    let mut items: Vec<Item> = PROVIDERS
        .iter()
        .map(|p| Item {
            name: p.name.into(),
            note: p.url.into(),
        })
        .collect();
    items.push(Item {
        name: "Another provider".into(),
        note: "You give its address and the model's name".into(),
    });
    let picked = pick::pick(
        "Which provider should your agents use?",
        &[
            "Agents think with a provider's model, on your own account there.",
            "For OpenAI's and Google's models, choose OpenRouter.",
        ],
        &items,
        false,
    )?;
    let Picked::Listed(n) = picked else {
        return Err("no provider was chosen".into());
    };
    match PROVIDERS.get(n) {
        Some(provider) => ask_which(provider),
        None => ask_address(),
    }
}

fn ask_which(provider: &Provider) -> Result<Model, String> {
    let items: Vec<Item> = provider
        .models()
        .iter()
        .map(|m| Item {
            name: m.id.clone(),
            note: format!("${:.2} in, ${:.2} out", m.input, m.output),
        })
        .collect();
    loop {
        let picked = pick::pick(
            "Which model should your agents start with?",
            &[
                "Each agent can use another later. Prices are for a million tokens, about",
                "750,000 words, and may have changed. A newer model? Type its name.",
            ],
            &items,
            true,
        )?;
        match picked {
            Picked::Listed(n) => return Ok(provider.model(Some(&items[n].name))),
            Picked::Typed(name) if model_name(&name) => return Ok(provider.model(Some(&name))),
            Picked::Typed(_) => println!("  A model's name has no quotes or commas."),
        }
    }
}

/// A model's name is written into quoted lines, and into a list with commas.
fn model_name(name: &str) -> bool {
    plain(name) && !name.contains(',')
}

fn ask_address() -> Result<Model, String> {
    ask::heading(
        "What is the provider's address?",
        &[
            "Its web address for Anthropic's Messages format. Look for",
            "\"Anthropic-compatible\" or \"Claude Code\" in the provider's documentation.",
            &format!("For example, DeepSeek's is {}", DEEPSEEK.url),
        ],
    );
    let url = until(address)?;
    ask::heading(
        "Which model should your agents start with?",
        &["Its name, as your provider writes it."],
    );
    let name = until(|typed| {
        if model_name(typed) {
            Ok(typed.to_string())
        } else {
            Err("Type the model's name.".into())
        }
    })?;
    Ok(Model {
        name,
        provider: host(&url),
        listed: Vec::new(),
        url,
        key: NO_KEY.into(),
        kept: None,
    })
}

/// The name in an address, for a provider that is not in the list.
fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.split(['/', ':']).next().unwrap_or(rest).to_string()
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
        Some(rest) if plain(rest) => {
            let url = typed.trim_end_matches('/');
            // Often copied whole: agent-workspace adds the end itself.
            let url = url.trim_end_matches("/messages").trim_end_matches("/v1");
            Ok(url.into())
        }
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
        assert_eq!(of(None), ANTHROPIC.model(None));
        assert_eq!(of(Some("deepseek-flash")).url, DEEPSEEK.url);
        assert!(!of(None).is_local());
    }

    #[test]
    fn a_key_goes_only_to_a_safe_address() {
        assert_eq!(address("https://a.example/").unwrap(), "https://a.example");
        assert!(address("http://127.0.0.1:8080").is_ok());
        let whole = address("https://a.example/api/v1/messages");
        assert_eq!(whole.unwrap(), "https://a.example/api");
        let deepseek = DEEPSEEK.model(None);
        assert!(of_another("sk-ant-1", &deepseek) && !of_another("sk-1", &deepseek));
        assert!(!of_another("sk-ant-1", &ANTHROPIC.model(None)));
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
    fn every_provider_has_models_to_offer() {
        for provider in PROVIDERS {
            let models = provider.models();
            assert!(!models.is_empty(), "{}", provider.name);
            assert!(models.iter().all(|m| model_name(&m.id)), "{models:?}");
            // The first is the one chosen, and none is named twice.
            let last = provider.model(Some(&models[models.len() - 1].id));
            assert_eq!(last.offered()[0], last.name);
            assert_eq!(last.offered().len(), models.len());
        }
        assert_eq!(host("https://api.example.com:8443/v1"), "api.example.com");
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
