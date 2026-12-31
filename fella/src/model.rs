//! The model a new system's agents use: a provider's, with the person's own
//! API key, as nothing has to be downloaded for it. A local model through
//! Ollama is for who asks for one, with `--model`.

use crate::ask;
use crate::paint::good;

/// Where Ollama answers on this machine.
const OLLAMA: &str = "http://127.0.0.1:11434";

/// What stands where the key goes until a person puts theirs there.
pub const NO_KEY: &str = "put-your-api-key-here";

/// A company whose models take Anthropic's Messages API.
struct Provider {
    name: &'static str,
    /// How the names of its models start.
    models: &'static str,
    url: &'static str,
    /// The model used unless another is named.
    offered: &'static str,
}

const ANTHROPIC: Provider = Provider {
    name: "Anthropic",
    models: "claude-",
    url: "https://api.anthropic.com",
    offered: "claude-sonnet-5-5",
};

const DEEPSEEK: Provider = Provider {
    name: "DeepSeek",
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
}

impl Model {
    pub fn ollama(name: &str) -> Model {
        Model {
            name: name.into(),
            url: OLLAMA.into(),
            // Ollama reads no key, but agent-workspace wants one.
            key: "ollama".into(),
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
        }
    }
}

/// The model a new system uses. Only a provider's key is asked for: which
/// provider it is shows in the key, or in the model's name.
pub fn choose(named: Option<&str>) -> Result<Model, String> {
    let provider = match named {
        Some(name) if name.starts_with(ANTHROPIC.models) => Some(ANTHROPIC),
        Some(name) if name.starts_with(DEEPSEEK.models) => Some(DEEPSEEK),
        Some(name) => return Ok(Model::ollama(name)),
        None => None,
    };
    let later = |provider: Option<Provider>| {
        provider
            .unwrap_or(ANTHROPIC)
            .model(named, NO_KEY.to_string())
    };
    if !ask::in_terminal() {
        return Ok(later(provider));
    }
    let whose = provider
        .as_ref()
        .map_or("Anthropic or DeepSeek", |p| p.name);
    ask::heading(
        &format!("Paste your API key from {whose}"),
        &[
            "It stays on this computer, and no agent sees it.",
            "It does not show as you paste. Press Enter to add it later.",
        ],
    );
    loop {
        let key = ask::secret("  ")?;
        if key.is_empty() {
            return Ok(later(provider));
        }
        if !plain(&key) {
            println!("  A key has no spaces or quotes. Try again.");
            continue;
        }
        let found = match provider {
            Some(named) => named,
            None if key.starts_with("sk-ant-") => ANTHROPIC,
            // Others start their keys as DeepSeek does, and a key must not
            // be sent to a company it is not from.
            None if ask::yes_unless_no("This is not an Anthropic key. Is it from DeepSeek?")? => {
                DEEPSEEK
            }
            None => {
                return Err("only Anthropic's and DeepSeek's keys can be set up here. For another provider, see https://agentfellows.dev/docs/quickstart#another-model".into());
            }
        };
        let model = found.model(named, key);
        println!("  {} {}, with {}", good(), found.name, model.name);
        return Ok(model);
    }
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
    fn a_key_with_a_space_or_quote_is_not_one() {
        assert!(plain("sk-ant-api03_A-b"));
        assert!(!plain("") && !plain("a b") && !plain("a\"b"));
    }
}
