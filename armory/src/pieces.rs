//! Activepieces pieces as connectors (control-plane RFC 0070, step 5).
//!
//! An `activepieces` connector names a piece, an exact version, and for
//! each action the piece's own action and its inputs. A piece is someone
//! else's code, so it runs the way RFC 0018 runs an MCP program, and more
//! tightly:
//!
//! - **Installed apart, never at call time.** [`Pieces::install`] puts the
//!   package at its exact version in a folder of its own, with npm's
//!   install scripts off. [`Pieces::perform`] runs only what is there.
//! - **In macOS's sandbox,** under the same Seatbelt profile as a program
//!   (nothing of the user's home but the piece, writes only in its own
//!   home, no Keychain), with one change: no network at all but this
//!   machine's port where the call's proxy listens.
//! - **With a stand-in token.** The piece's sign-in is filled with the
//!   proxy's stand-in, in the shape the manifest names. The proxy
//!   ([`crate::proxy`]) reaches only the connector's hosts over HTTPS and
//!   puts the key in there; the key never enters the sandbox: not its
//!   memory, its files or its environment.
//! - **The manifest's rules around it.** The input is checked against the
//!   action's schema, the settings an action needs are present, the
//!   piece's inputs are filled from the input and the settings, and the
//!   answer is cut as any action's is. What the piece sent is answered
//!   beside it, without the key.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::draft::Draft;
use crate::manifest::{Kind, Manifest, Piece, PieceAuth, Provider};
use crate::program::{self, Confine, Program, SANDBOX_EXEC};
use crate::proxy::{self, Proxy, Seen};
use crate::template::{self, Context};

/// The script the sandbox runs: it runs one action and answers it.
const RUNNER: &str = include_str!("pieces_runner.cjs");

/// How long an action may run, unless its manifest says.
const RUN: Duration = Duration::from_secs(120);

/// Where pieces are installed and run.
#[derive(Clone, Debug)]
pub struct Pieces {
    /// One folder per package and version, made by [`Pieces::install`].
    pub cache: PathBuf,
    /// Where calls run: each gets a home of its own inside `home`, and
    /// may never reach the paths in `never`.
    pub confine: Confine,
    /// The `PATH` `node` and `npm` are looked for on.
    pub search: String,
}

/// An action's answer, and every request the piece sent for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Ran {
    pub answer: Value,
    pub seen: Vec<Seen>,
}

impl Pieces {
    /// The folder `piece` is installed in.
    pub fn folder(&self, piece: &Piece) -> PathBuf {
        let name = piece.package.trim_start_matches('@').replace('/', "-");
        self.cache.join(format!("{name}@{}", piece.version))
    }

    /// The package's own folder, where its `package.json` is.
    fn package(&self, piece: &Piece) -> PathBuf {
        self.folder(piece).join("node_modules").join(&piece.package)
    }

    /// Installs `piece` at its exact version, unless it is there, with
    /// npm's install scripts off. Answers the package's folder.
    pub async fn install(&self, piece: &Piece) -> Result<PathBuf, String> {
        let package = self.package(piece);
        if package.join("package.json").is_file() {
            return Ok(package);
        }
        let npm = program::find("npm", &self.search)
            .ok_or("npm is not installed on this machine: pieces need Node")?;
        let folder = self.folder(piece);
        std::fs::create_dir_all(&folder)
            .map_err(|e| format!("the piece's folder {}: {e}", folder.display()))?;
        let out = Command::new(npm)
            .args([
                "install",
                "--ignore-scripts",
                "--no-audit",
                "--no-fund",
                "--omit=dev",
            ])
            .arg("--prefix")
            .arg(&folder)
            .arg(format!("{}@{}", piece.package, piece.version))
            .env("PATH", &self.search)
            .output()
            .await
            .map_err(|e| format!("running npm: {e}"))?;
        if !out.status.success() || !package.join("package.json").is_file() {
            let why = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "installing {}@{}: {}",
                piece.package,
                piece.version,
                why.trim()
            ));
        }
        Ok(package)
    }

    /// Runs `action` of an `activepieces` connector with `key`, which only
    /// the proxy holds.
    pub async fn perform(
        &self,
        m: &Manifest,
        provider: &Provider,
        action: &str,
        input: &Value,
        settings: &Map<String, Value>,
        key: &str,
    ) -> Result<Ran, String> {
        let c = &m.connector;
        let (Kind::Activepieces, Some(piece)) = (c.kind, &c.piece) else {
            return Err(format!("{} is not an Activepieces connector", c.name));
        };
        let a = m
            .action(action)
            .ok_or_else(|| format!("{} has no action {action}", c.name))?;
        let piece_action = a
            .piece_action
            .as_deref()
            .ok_or_else(|| format!("{}.{action} names no piece action", c.name))?;
        crate::input::check(&a.input, input)?;
        let values = crate::engine::setting_values(m, settings)?;
        for n in &a.needs {
            if !values.contains_key(n) {
                return Err(format!(
                    "{}.{action} needs the connection's {n}, which is not set",
                    c.name
                ));
            }
        }
        let cx = Context {
            input,
            settings: &values,
            cursor: None,
            answer: None,
        };
        let props = match &a.props {
            Some(p) => template::fill_json(p, &cx)?,
            None => input.clone(),
        };
        // A piece's addresses are its own; a person may send them to a
        // stand-in on this machine, as they may set any connection's base.
        let instead = match c
            .base_setting
            .as_ref()
            .and_then(|n| settings.get(n))
            .and_then(Value::as_str)
        {
            Some(set) if set.trim_end_matches('/') != c.base.trim_end_matches('/') => Some(
                reqwest::Url::parse(set)
                    .map_err(|_| format!("{}'s address {set:?} is not an address", c.name))?,
            ),
            _ => None,
        };
        let package = self.package(piece);
        if !package.join("package.json").is_file() {
            return Err(format!(
                "{}@{} is not installed here: install it first",
                piece.package, piece.version
            ));
        }
        let proxy = Proxy::start(&c.name, provider, &c.hosts, key, instead).await?;
        let auth = match &piece.auth {
            PieceAuth::SecretText => {
                json!({ "type": "SECRET_TEXT", "secret_text": proxy.stand_in() })
            }
            PieceAuth::OAuth2 => {
                json!({ "type": "OAUTH2", "access_token": proxy.stand_in(), "data": {} })
            }
            PieceAuth::Custom(field) => {
                json!({ "type": "CUSTOM_AUTH", "props": { field.as_str(): proxy.stand_in() } })
            }
        };
        let job = json!({
            "module": package.to_string_lossy(),
            "action": piece_action,
            "auth": auth,
            "props": props,
        });
        let wait = a.timeout_secs.map_or(RUN, Duration::from_secs);
        let said = self.run(&c.name, &package, &proxy, &job, wait).await?;
        let last = match said {
            Said::Ok(v) => v,
            Said::Error(why) => return Err(format!("{}.{action}: {why}", c.name)),
        };
        let items = match &a.answer.items {
            Some(at) => {
                let list = if at.is_empty() {
                    Some(&last)
                } else {
                    last.pointer(at)
                };
                list.and_then(Value::as_array)
                    .cloned()
                    .ok_or_else(|| format!("{}.{action}: the answer has no list at {at}", c.name))?
            }
            None => Vec::new(),
        };
        let answer = crate::engine::answer_of(a, input, &values, items, &last)?;
        Ok(Ran {
            answer,
            seen: proxy.seen(),
        })
    }

    /// Runs the runner on `job` in the sandbox, in a home of its own made
    /// for this call and removed after.
    async fn run(
        &self,
        connector: &str,
        package: &Path,
        proxy: &Proxy,
        job: &Value,
        wait: Duration,
    ) -> Result<Said, String> {
        if !Path::new(SANDBOX_EXEC).exists() {
            return Err(
                "this machine has no sandbox for pieces: macOS's sandbox-exec is needed".into(),
            );
        }
        let node = program::find("node", &self.search)
            .ok_or("node is not installed on this machine: pieces need it")?;
        let node = program::real(&node);
        let mut id = [0u8; 8];
        getrandom::fill(&mut id).map_err(|e| e.to_string())?;
        let id: String = id.iter().map(|b| format!("{b:02x}")).collect();
        let home = self.confine.home.join(format!("{connector}-{id}"));
        std::fs::create_dir_all(home.join("tmp"))
            .map_err(|e| format!("the call's home {}: {e}", home.display()))?;
        let home = program::real(&home);
        let ran = self.run_in(&home, &node, package, proxy, job, wait).await;
        let _ = std::fs::remove_dir_all(&home);
        ran
    }

    async fn run_in(
        &self,
        home: &Path,
        node: &Path,
        package: &Path,
        proxy: &Proxy,
        job: &Value,
        wait: Duration,
    ) -> Result<Said, String> {
        let write = |name: &str, text: &str| {
            std::fs::write(home.join(name), text).map_err(|e| format!("writing {name}: {e}"))
        };
        write("runner.cjs", RUNNER)?;
        write("authority.pem", proxy.certificate())?;
        let confine = Confine {
            user_home: program::real(&self.confine.user_home),
            home: home.to_path_buf(),
            never: self
                .confine
                .never
                .iter()
                .map(|n| program::real(n))
                .collect(),
        };
        let p = Program {
            command: vec![node.to_string_lossy().into_owned()],
            read: vec![program::real(package)],
            network: false,
            ..Program::default()
        };
        let port = proxy
            .address()
            .rsplit(':')
            .next()
            .unwrap_or_default()
            .to_string();
        // The program's profile, which denies every network, and after it,
        // overriding that, the one address the piece may reach.
        let mut profile = program::profile(&p, &confine, &program::installation(node));
        profile.push_str(&format!(
            "(allow network-outbound (remote ip \"localhost:{port}\"))\n"
        ));
        let mut path = vec![node.parent().unwrap_or(Path::new("/")).to_path_buf()];
        path.extend(program::SYSTEM_PATH.iter().map(PathBuf::from));
        let path = std::env::join_paths(path).map_err(|e| e.to_string())?;
        let address = proxy.address();
        let mut child = Command::new(SANDBOX_EXEC)
            .arg("-p")
            .arg(&profile)
            .arg(node)
            .arg(home.join("runner.cjs"))
            .env_clear()
            .env("PATH", path)
            .env("HOME", home)
            .env("TMPDIR", home.join("tmp"))
            // Node's own requests tunnel through the proxy with these, and
            // axios reads the same names.
            .env("HTTPS_PROXY", &address)
            .env("HTTP_PROXY", &address)
            .env("https_proxy", &address)
            .env("http_proxy", &address)
            // A request to the proxy itself, as axios sends one, is not sent
            // through the proxy again; the sandbox allows nothing else here.
            .env("NO_PROXY", "127.0.0.1,localhost")
            .env("no_proxy", "127.0.0.1,localhost")
            .env("NODE_USE_ENV_PROXY", "1")
            .env("NODE_EXTRA_CA_CERTS", home.join("authority.pem"))
            .current_dir(home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("starting the piece: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("the piece has no input")?;
        stdin
            .write_all(job.to_string().as_bytes())
            .await
            .map_err(|e| format!("giving the piece its job: {e}"))?;
        drop(stdin);
        let mut stdout = child.stdout.take().ok_or("the piece has no output")?;
        let mut stderr = child.stderr.take().ok_or("the piece has no errors")?;
        // Its errors are read beside its output, so a piece that writes many
        // never stops waiting for them to be read.
        let errors = tokio::spawn(async move {
            let mut kept = Vec::new();
            let _ = (&mut stderr).take(64 * 1024).read_to_end(&mut kept).await;
            kept
        });
        let read = async {
            let mut out = Vec::new();
            (&mut stdout)
                .take(proxy::MAX_BODY as u64 + 1)
                .read_to_end(&mut out)
                .await
                .map_err(|e| e.to_string())?;
            let _ = child.wait().await;
            Ok::<_, String>(out)
        };
        let out = tokio::time::timeout(wait, read)
            .await
            .map_err(|_| format!("the piece took more than {} seconds", wait.as_secs()))??;
        let errors = errors.await.unwrap_or_default();
        if out.len() > proxy::MAX_BODY {
            return Err("the piece's answer is too large".into());
        }
        said(&out, &errors)
    }
}

/// Where Activepieces publishes each piece's metadata: its actions,
/// their inputs and its sign-in, as data.
pub const METADATA: &str = "https://cloud.activepieces.com/api/v1/pieces";

/// A piece's published metadata from `base` ([`METADATA`] or a stand-in),
/// at `version` or the latest. Read as data: no code of the piece runs.
pub async fn metadata(base: &str, package: &str, version: Option<&str>) -> Result<Value, String> {
    let named = package
        .strip_prefix("@activepieces/piece-")
        .is_some_and(|n| {
            !n.is_empty()
                && n.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        });
    if !named {
        return Err(format!(
            "{package} is not an Activepieces piece: @activepieces/piece-<name>"
        ));
    }
    let mut url = reqwest::Url::parse(&format!("{}/{package}", base.trim_end_matches('/')))
        .map_err(|_| format!("{base} is not an address"))?;
    if let Some(v) = version {
        url.query_pairs_mut().append_pair("version", v);
    }
    crate::draft::fetch_json(url.as_str()).await
}

/// A connector and its provider drafted from a piece's metadata, its
/// requests allowed to `hosts` alone. Each action's inputs come from the
/// piece's props; its level from the piece's own classification.
pub fn draft(meta: &Value, hosts: &[String], name: Option<&str>) -> Result<Draft, String> {
    use crate::draft::{one_line, snake, toml_inline, toml_string};
    let package = meta["name"]
        .as_str()
        .ok_or("the metadata names no package")?;
    let version = meta["version"]
        .as_str()
        .ok_or("the metadata names no version")?;
    let short = package
        .strip_prefix("@activepieces/piece-")
        .ok_or_else(|| format!("{package} is not an Activepieces piece"))?;
    let name = name.map_or_else(|| format!("{}_piece", snake(short)), String::from);
    let title = meta["displayName"].as_str().unwrap_or(short);
    let auths: Vec<&Value> = match &meta["auth"] {
        Value::Array(list) => list.iter().collect(),
        Value::Null => Vec::new(),
        one => vec![one],
    };
    if hosts.is_empty() {
        let mut seen: Vec<String> = auths
            .iter()
            .flat_map(|a| [&a["authUrl"], &a["tokenUrl"]])
            .filter_map(Value::as_str)
            .filter_map(|u| reqwest::Url::parse(u).ok()?.host_str().map(String::from))
            .collect();
        seen.dedup();
        let hint = if seen.is_empty() {
            String::new()
        } else {
            format!(" (its sign-in is at {})", seen.join(", "))
        };
        return Err(format!(
            "name the hosts {package} reaches with --host{hint}: the proxy lets it reach those alone"
        ));
    }
    let mut notes = vec![format!(
        "{package} reaches {} alone, through the proxy: a host it needs and is not listed is refused",
        hosts.join(", ")
    )];
    // The sign-in: a secret text, else a custom field holding a secret,
    // else OAuth 2's token, which a person pastes for now.
    let of = |kind: &str| auths.iter().find(|a| a["type"] == kind);
    // A custom sign-in's field that holds a secret, the required one first.
    let custom = of("CUSTOM_AUTH").and_then(|c| {
        let props = c["props"].as_object()?;
        let secret = |required: bool| {
            props
                .iter()
                .find(|(_, v)| v["type"] == "SECRET_TEXT" && (!required || v["required"] == true))
        };
        let (field, _) = secret(true).or_else(|| secret(false))?;
        let others: Vec<String> = props.keys().filter(|k| *k != field).cloned().collect();
        Some((field.clone(), others))
    });
    let auth = if of("SECRET_TEXT").is_some() {
        "\"secret_text\"".to_string()
    } else if let Some((field, others)) = custom {
        if !others.is_empty() {
            notes.push(format!(
                "its sign-in's other fields are left empty: {}",
                others.join(", ")
            ));
        }
        format!("{{ custom = {} }}", toml_string(&field))
    } else if of("OAUTH2").is_some() {
        notes.push(
            "it signs in with OAuth 2: its token is a key a person gives for now, as the broker does not yet sign pieces in".into(),
        );
        "\"oauth2\"".to_string()
    } else {
        return Err(format!("{package} signs in no way the adaptor offers"));
    };
    let category = meta["categories"][0]
        .as_str()
        .map(|c| format!("category = {}\n", toml_string(&snake(c))))
        .unwrap_or_default();
    let base = format!("https://{}", hosts[0]);
    let mut c = format!(
        "# Drafted from the Activepieces piece {package} {version} (MIT),\n\
         # https://github.com/activepieces/activepieces. Check every line before\n\
         # it is used.\n\n\
         [connector]\nname = {}\ntitle = {}\n{category}kind = \"activepieces\"\n\
         provider = {}\nsecrets = [{}]\nhosts = {}\nbase = {}\n\
         # A stand-in on this machine instead, for trying it; only a person sets it.\n\
         base_setting = \"api\"\nlimits = {{ per_minute = 60, per_day = 2000 }}\n\n\
         [connector.piece]\npackage = {}\nversion = {}\nauth = {auth}\n\n\
         [[setting]]\nname = \"api\"\n\
         description = \"Where the piece's requests go instead: a stand-in on this machine, for trying it.\"\n\
         default = {}\nsends_key = true\n",
        toml_string(&name),
        toml_string(title),
        toml_string(&name),
        toml_string(&format!("{name}_token")),
        toml_inline(&json!(hosts)),
        toml_string(&base),
        toml_string(package),
        toml_string(version),
        toml_string(&base),
    );
    let actions = meta["actions"]
        .as_object()
        .ok_or("the metadata lists no actions")?;
    let mut used = std::collections::BTreeSet::new();
    for (key, a) in actions.iter().collect::<std::collections::BTreeMap<_, _>>() {
        let mut action = snake(key);
        while !used.insert(action.clone()) {
            action.push('_');
        }
        let level = match a["classification"].as_str() {
            Some("READ" | "SEARCH") => "read",
            Some("DESTRUCTIVE") => "destructive",
            _ => "write",
        };
        let (input, left_out) = input_of(&a["props"]);
        if !left_out.is_empty() {
            notes.push(format!("{action}: left out {}", left_out.join(", ")));
        }
        let words = a["aiMetadata"]["description"]
            .as_str()
            .or_else(|| a["description"].as_str())
            .unwrap_or("");
        c.push_str(&format!(
            "\n[[action]]\nname = {}\nabout = {}\ndescription = {}\nlevel = \"{level}\"\n{}piece_action = {}\ninput = {}\n",
            toml_string(&action),
            toml_string(&one_line(a["displayName"].as_str().unwrap_or(key))),
            toml_string(&one_line(words)),
            if level == "read" { "outside = true\n" } else { "" },
            toml_string(key),
            toml_inline(&input),
        ));
    }
    notes.push("levels are the piece's own classification: check each".into());
    notes.push("mark `public` each action whose result reaches people outside the project".into());
    notes.push("answers are the piece's whole result: cut each with answer.keep".into());
    let provider = format!(
        "# {title}: the token the piece's sign-in holds, sent as a bearer token\n\
         # by the broker's proxy. Check how the service takes it.\n\
         [provider]\nname = {}\ntitle = {}\nkind = \"bearer\"\n",
        toml_string(&name),
        toml_string(title),
    );
    let m = Manifest::parse(&c)?;
    let p = Provider::parse(&provider)?;
    let problems = m.check(&p);
    if !problems.is_empty() {
        return Err(format!("the draft does not check: {}", problems.join("; ")));
    }
    Ok(Draft {
        name,
        provider_toml: provider,
        connector_toml: c,
        notes,
    })
}

/// A piece's props as an input schema, and the props left out: those
/// only shown (markdown), and those the adaptor cannot fill (files, and
/// props that depend on others).
fn input_of(props: &Value) -> (Value, Vec<String>) {
    let mut properties = Map::new();
    let mut required = Vec::new();
    let mut left_out = Vec::new();
    for (k, p) in props.as_object().into_iter().flatten() {
        let ty = p["type"].as_str().unwrap_or("");
        let schema = match ty {
            "SHORT_TEXT" | "LONG_TEXT" | "DATE_TIME" | "DROPDOWN" | "SECRET_TEXT" => {
                json!({ "type": "string" })
            }
            "STATIC_DROPDOWN" => {
                let values: Vec<Value> = p["options"]["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|o| o["value"].clone())
                    .collect();
                if values.iter().all(Value::is_string) && !values.is_empty() {
                    json!({ "type": "string", "enum": values })
                } else {
                    json!({})
                }
            }
            "NUMBER" => json!({ "type": "number" }),
            "CHECKBOX" => json!({ "type": "boolean" }),
            "JSON" | "OBJECT" => json!({ "type": "object" }),
            "ARRAY" | "MULTI_SELECT_DROPDOWN" | "STATIC_MULTI_SELECT_DROPDOWN" => {
                json!({ "type": "array" })
            }
            "MARKDOWN" => continue,
            _ => {
                left_out.push(format!("{k} ({})", ty.to_ascii_lowercase()));
                continue;
            }
        };
        let mut schema = schema;
        let words = [p["displayName"].as_str(), p["description"].as_str()]
            .into_iter()
            .flatten()
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(": ");
        if !words.is_empty()
            && let Some(o) = schema.as_object_mut()
        {
            o.insert("description".into(), json!(crate::draft::one_line(&words)));
        }
        if p["required"] == true {
            required.push(json!(k));
        }
        properties.insert(k.clone(), schema);
    }
    let mut input =
        json!({ "type": "object", "properties": properties, "additionalProperties": false });
    if !required.is_empty() {
        input["required"] = Value::Array(required);
    }
    (input, left_out)
}

/// What the runner said: an answer or an error.
#[derive(Debug, PartialEq)]
enum Said {
    Ok(Value),
    Error(String),
}

/// The runner's last line, or its errors' last words when it said none.
fn said(out: &[u8], errors: &[u8]) -> Result<Said, String> {
    let text = String::from_utf8_lossy(out);
    let last = text.lines().rev().find(|l| !l.trim().is_empty());
    let parsed = last.and_then(|l| serde_json::from_str::<Value>(l).ok());
    match parsed {
        Some(v) if v.get("ok").is_some() => Ok(Said::Ok(v["ok"].clone())),
        Some(v) if v.get("error").is_some() => Ok(Said::Error(
            v["error"]
                .as_str()
                .unwrap_or("the piece failed")
                .to_string(),
        )),
        _ => {
            let errors = String::from_utf8_lossy(errors);
            let tail: String = errors
                .trim()
                .chars()
                .rev()
                .take(500)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            Err(format!("the piece answered nothing: {tail}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_runner_s_last_line_is_its_answer() {
        assert_eq!(
            said(b"{\"ok\":{\"ts\":\"1\"}}\n", b""),
            Ok(Said::Ok(json!({ "ts": "1" })))
        );
        assert_eq!(
            said(b"{\"error\":\"not_in_channel\"}\n", b""),
            Ok(Said::Error("not_in_channel".into()))
        );
        assert!(
            said(b"", b"SyntaxError: bad")
                .unwrap_err()
                .contains("SyntaxError")
        );
    }
}
