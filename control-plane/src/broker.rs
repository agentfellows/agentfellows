//! The way to the broker (RFC 0002): `fella-broker`, the only program
//! that reads keys, does what the server asks over a Unix socket in a
//! directory only their user may open, so nothing on the network or in a
//! sandbox can reach it. The server asks it to do one connector action on
//! a grant; to put, check or remove a key a person gave; and for the
//! store's status. No answer holds a key.
//!
//! This module is the requests and the client the server uses; the
//! broker itself is a program of the server's crate.

use std::path::{Path, PathBuf};
use std::time::Duration;

use agent_coffer::Secret;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// One connector action, on the grant `holder` has to use its keys
/// through `tool`.
#[derive(Debug, Serialize, Deserialize)]
pub struct Perform {
    pub project_id: String,
    pub holder: String,
    pub tool: String,
    pub arguments: Value,
    /// The connector's settings in the project, such as an account's
    /// handle: none is a secret.
    #[serde(default)]
    pub settings: Map<String, Value>,
}

/// A key a person gave, on its way to the store.
#[derive(Serialize, Deserialize)]
pub struct Key {
    pub value: String,
}

/// What came of trying a connector's key against its service.
#[derive(Debug, Serialize, Deserialize, PartialEq)]
pub struct Checked {
    pub ok: bool,
    pub message: String,
}

/// A sign-in to a connection's service begun by a person (RFC 0013): the
/// broker keeps what proves the answer is this sign-in's, and answers the
/// service's approval page.
#[derive(Debug, Serialize, Deserialize)]
pub struct SignInStart {
    pub project_id: String,
    pub connection: String,
    pub connector: String,
    /// The connection's settings.
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// The server's address the service sends the person back to.
    pub redirect: String,
    /// Where the person goes once signed in, such as the app's page.
    #[serde(default)]
    pub return_to: Option<String>,
    /// Who began it, as the audit chain names them.
    pub actor: crate::audit::Actor,
    /// The person chooses a place as they sign in, where the connector
    /// has a way to (its manifest's pick, RFC 0016), such as a Drive
    /// folder they already have.
    #[serde(default)]
    pub pick: bool,
}

/// An app registered with a provider that people sign in to: its id,
/// which the provider's page names, and its secret, if it has one.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SignInApp {
    pub client_id: String,
    #[serde(default)]
    pub client_secret: Option<String>,
}

impl std::fmt::Debug for SignInApp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignInApp")
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

/// The service's page to send the person to.
#[derive(Debug, Serialize, Deserialize)]
pub struct SignInStarted {
    pub url: String,
}

/// What the service sent the person back with.
#[derive(Debug, Serialize, Deserialize)]
pub struct SignInFinish {
    pub state: String,
    pub code: String,
    /// The other parameters the service sent the person back with, such as
    /// what they chose for a sign-in that picks (RFC 0016).
    #[serde(default)]
    pub returned: std::collections::BTreeMap<String, String>,
}

/// What to make for a connection, with its settings (RFC 0017).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Make {
    pub project_id: String,
    pub connection: String,
    pub settings: Map<String, Value>,
}

/// A project's knowledge folder (RFC 0020): the folder connection that
/// holds it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KnowledgePlace {
    pub project_id: String,
    pub place: String,
}

/// A file in a knowledge folder, as a scan finds it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnownFile {
    pub path: String,
    pub size: u64,
    pub modified: u64,
}

/// Files of a knowledge folder to read, each at most a mebibyte.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KnowledgeRead {
    pub project_id: String,
    pub place: String,
    pub paths: Vec<String>,
}

/// A file read: its text, or why it could not be.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeText {
    pub path: String,
    pub text: Option<String>,
    pub why: Option<String>,
}

/// A Markdown file to write into a knowledge folder; one already there is
/// kept under `.versions/` first.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KnowledgeWrite {
    pub project_id: String,
    pub place: String,
    pub path: String,
    pub text: String,
}

/// A file of a knowledge folder whose earlier copies are asked for.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KnowledgeVersions {
    pub project_id: String,
    pub place: String,
    pub path: String,
}

/// A file of a knowledge folder to move, with its earlier copies; `to`
/// must not be there.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KnowledgeMove {
    pub project_id: String,
    pub place: String,
    pub from: String,
    pub to: String,
}

/// An agent's own folder to remove for good, `Agents/<its name>`, for an
/// agent deleted for good (RFC 0076): the broker removes no other.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KnowledgeRemove {
    pub project_id: String,
    pub place: String,
    pub folder: String,
}

/// The most bytes of a file added to a knowledge folder whole, such as an
/// upload (RFC 0022) or a file a person adds (RFC 0023).
pub const FILE_BYTES: usize = 20 << 20;

/// The model calls the relay passes on (RFC 0062, section 4b): a sandbox
/// host's agent-workspace asks the model through the server, and the
/// broker adds the key. Anthropic's Messages API, a reply and a count of a
/// request's tokens, and nothing else of the provider's.
pub const RELAY_PATHS: &[&str] = &["v1/messages", "v1/messages/count_tokens"];

/// The headers of a model call the relay passes on. The key is the
/// broker's to add, and nothing else of the host's goes further.
pub const RELAY_HEADERS: &[&str] = &[
    "content-type",
    "accept",
    "anthropic-version",
    "anthropic-beta",
];

/// The most bytes of one model call through the relay: Anthropic's own
/// limit on a request.
pub const RELAY_BYTES: usize = 32 << 20;

/// A file of any kind to add to a knowledge folder, its bytes the body:
/// never over one already there, a taken name numbered (`brief (2).pdf`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileAdd {
    pub project_id: String,
    pub place: String,
    pub path: String,
}

/// A file of a knowledge folder to read whole, at most `max` bytes.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FileGet {
    pub project_id: String,
    pub place: String,
    pub path: String,
    pub max: usize,
}

/// What changed in a connection's place since a token (RFC 0020); without
/// one, the token to begin from.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChangesSince {
    pub project_id: String,
    pub connection: String,
    #[serde(default)]
    pub since: Option<String>,
}

/// A sign-in done: the tokens are in the store, under the connection.
#[derive(Debug, Serialize, Deserialize)]
pub struct SignedIn {
    pub project_id: String,
    pub connection: String,
    /// The tokens' name in the manifest, as audit names a key.
    pub secret: String,
    pub actor: crate::audit::Actor,
    pub return_to: Option<String>,
    /// The connector, by name.
    #[serde(default)]
    pub connector: String,
    /// Settings the sign-in made, such as the folder its actions are kept
    /// to, for the server to keep.
    #[serde(default)]
    pub settings: Map<String, Value>,
    /// For an MCP server, the tools it listed once signed in.
    #[serde(default)]
    pub mcp_tools: Option<Vec<agent_armory::mcp::Tool>>,
}

/// A person's sign-in to an MCP server (RFC 0013 step 4): the broker finds
/// how from the server, registers the application with it once as
/// `client_name`, and answers its approval page.
#[derive(Debug, Serialize, Deserialize)]
pub struct McpSignInStart {
    pub project_id: String,
    /// The connection's name.
    pub server: String,
    pub url: String,
    pub client_name: String,
    /// The server's address the service sends the person back to.
    pub redirect: String,
    #[serde(default)]
    pub return_to: Option<String>,
    pub actor: crate::audit::Actor,
}

/// An MCP server of a project, for the broker to list or forget.
#[derive(Debug, Serialize, Deserialize)]
pub struct McpServer {
    pub project_id: String,
    pub server: String,
    pub url: String,
}

/// Where the keys are kept and whether they can be read: names, never
/// values.
#[derive(Debug, Serialize, Deserialize)]
pub struct StoreStatus {
    /// What it is, in a phrase, such as "secrets file /home/ada/secrets".
    pub describe: String,
    /// "ok" or "down".
    pub status: String,
    pub detail: String,
    /// Whether keys can be put and removed through the server.
    pub writable: bool,
    /// The keys it holds, by name. Empty when it is down.
    pub names: Vec<String>,
}

/// The socket `FELLA_BROKER_SOCKET` names, or `~/.fella/broker/broker.sock`.
pub fn default_socket() -> Result<PathBuf, String> {
    match std::env::var("FELLA_BROKER_SOCKET") {
        Ok(path) if !path.trim().is_empty() => Ok(PathBuf::from(path)),
        _ => match std::env::var("HOME") {
            Ok(home) if !home.is_empty() => {
                Ok(PathBuf::from(home).join(".fella/broker/broker.sock"))
            }
            _ => Err("set HOME or FELLA_BROKER_SOCKET".into()),
        },
    }
}

/// The server's client of the broker. Cloning is cheap.
#[derive(Clone, Debug)]
pub struct Client {
    http: reqwest::Client,
    /// For the relay's model calls, which may stream for many minutes, so
    /// with no limit on the whole request.
    relay_http: reqwest::Client,
    socket: PathBuf,
}

/// The address requests are sent to. Over a Unix socket the host is not
/// looked up; it only fills the URL.
const BASE: &str = "http://broker";

impl Client {
    /// A client of the broker listening on `socket`. Nothing is sent until
    /// it is used, so the broker may start after the server.
    pub fn new(socket: impl Into<PathBuf>) -> Result<Client, String> {
        let socket = socket.into();
        let http = reqwest::Client::builder()
            .unix_socket(socket.as_path())
            .timeout(Duration::from_secs(60))
            .build()
            .map_err(|e| format!("the broker's client: {e}"))?;
        let relay_http = reqwest::Client::builder()
            .unix_socket(socket.as_path())
            .read_timeout(Duration::from_secs(300))
            .build()
            .map_err(|e| format!("the broker's client: {e}"))?;
        Ok(Client {
            http,
            relay_http,
            socket,
        })
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    async fn call<T: DeserializeOwned>(&self, req: reqwest::RequestBuilder) -> Result<T, String> {
        let resp = req.send().await.map_err(|e| {
            format!(
                "the broker at {} cannot be reached (is fella-broker running?): {}",
                self.socket.display(),
                e.without_url()
            )
        })?;
        let status = resp.status();
        if !status.is_success() {
            return Err(format!("the broker answered {status}"));
        }
        resp.json()
            .await
            .map_err(|e| format!("the broker's answer: {}", e.without_url()))
    }

    pub async fn status(&self) -> Result<StoreStatus, String> {
        self.call(self.http.get(format!("{BASE}/v1/store"))).await
    }

    pub async fn put(&self, name: &str, value: &Secret) -> Result<(), String> {
        let key = Key {
            value: value.expose().to_string(),
        };
        let req = self.http.put(format!("{BASE}/v1/store/{name}")).json(&key);
        // The broker's answer is a Result, which serde writes as
        // {"Ok": ...} or {"Err": "why"}.
        self.call::<Result<(), String>>(req).await?
    }

    /// Puts `value` under `name`, answering whether it was not already
    /// there as it is.
    pub async fn replace(&self, name: &str, value: &Secret) -> Result<bool, String> {
        let key = Key {
            value: value.expose().to_string(),
        };
        let req = self
            .http
            .put(format!("{BASE}/v1/store/{name}/replace"))
            .json(&key);
        self.call::<Result<bool, String>>(req).await?
    }

    pub async fn remove(&self, name: &str) -> Result<(), String> {
        let req = self.http.delete(format!("{BASE}/v1/store/{name}"));
        self.call::<Result<(), String>>(req).await?
    }

    /// Tries the project's key `secret` of the connection `connection`
    /// against its service, with the connection's settings.
    pub async fn check(
        &self,
        project_id: &str,
        connection: &str,
        secret: &str,
        settings: &Map<String, Value>,
    ) -> Result<Checked, String> {
        let req = self
            .http
            .post(format!("{BASE}/v1/check/{project_id}/{connection}"))
            .json(&json!({ "secret": secret, "settings": settings }));
        self.call::<Result<Checked, String>>(req).await?
    }

    /// Asks the project's command judge about `case` (RFC 0066): the broker
    /// reads the judge's settings and its key, which the server never sees.
    pub async fn judge(
        &self,
        project_id: &str,
        case: &crate::judge::Case,
    ) -> Result<crate::judge::Verdict, String> {
        let req = self
            .http
            .post(format!("{BASE}/v1/judge/{project_id}"))
            .json(case);
        self.call::<Result<crate::judge::Verdict, String>>(req)
            .await?
    }

    /// Begins a person's sign-in to a connection's service.
    pub async fn sign_in_start(&self, s: &SignInStart) -> Result<SignInStarted, String> {
        let req = self.http.post(format!("{BASE}/v1/sign-in/start")).json(s);
        self.call::<Result<SignInStarted, String>>(req).await?
    }

    /// Finishes it with what the service sent back.
    pub async fn sign_in_finish(&self, f: &SignInFinish) -> Result<SignedIn, String> {
        let req = self.http.post(format!("{BASE}/v1/sign-in/finish")).json(f);
        self.call::<Result<SignedIn, String>>(req).await?
    }

    /// Makes what a connection's connector makes once signed in, such as a
    /// Drive folder, with the sign-in it uses (RFC 0017).
    pub async fn make(&self, m: &Make) -> Result<Map<String, Value>, String> {
        let req = self.http.post(format!("{BASE}/v1/make")).json(m);
        self.call::<Result<Map<String, Value>, String>>(req).await?
    }

    /// The earlier copies of a Markdown file, newest first: each as the
    /// path it is kept at under `.versions/`.
    pub async fn knowledge_versions(
        &self,
        k: &KnowledgeVersions,
    ) -> Result<Vec<KnownFile>, String> {
        let req = self
            .http
            .post(format!("{BASE}/v1/knowledge/versions"))
            .json(k);
        self.call::<Result<Vec<KnownFile>, String>>(req).await?
    }

    /// Moves a file of a knowledge folder, its earlier copies with it.
    pub async fn knowledge_move(&self, k: &KnowledgeMove) -> Result<KnownFile, String> {
        let req = self.http.post(format!("{BASE}/v1/knowledge/move")).json(k);
        self.call::<Result<KnownFile, String>>(req).await?
    }

    /// Removes an agent's own folder of a knowledge folder with everything
    /// in it, earlier copies included. A folder not there is removed
    /// already, so asking again finishes a removal cut short.
    pub async fn knowledge_remove(&self, k: &KnowledgeRemove) -> Result<(), String> {
        let req = self
            .http
            .post(format!("{BASE}/v1/knowledge/remove"))
            // A bucket removes its files one by one.
            .timeout(Duration::from_secs(300))
            .json(k);
        self.call::<Result<(), String>>(req).await?
    }

    /// Whether a files place can be reached: its top folder listed once,
    /// so a bucket's wrong key or name is told when it is chosen.
    pub async fn knowledge_check(&self, k: &KnowledgePlace) -> Result<(), String> {
        let req = self.http.post(format!("{BASE}/v1/knowledge/check")).json(k);
        self.call::<Result<(), String>>(req).await?
    }

    /// Every file of a knowledge folder, of every kind, but those named
    /// with a leading dot, with its size and when it last changed.
    pub async fn knowledge_scan(&self, k: &KnowledgePlace) -> Result<Vec<KnownFile>, String> {
        let req = self.http.post(format!("{BASE}/v1/knowledge/scan")).json(k);
        self.call::<Result<Vec<KnownFile>, String>>(req).await?
    }

    /// The text of files of a knowledge folder.
    pub async fn knowledge_read(&self, k: &KnowledgeRead) -> Result<Vec<KnowledgeText>, String> {
        let req = self.http.post(format!("{BASE}/v1/knowledge/read")).json(k);
        self.call::<Result<Vec<KnowledgeText>, String>>(req).await?
    }

    /// Writes a Markdown file into a knowledge folder, answering it as a
    /// scan would.
    pub async fn knowledge_write(&self, k: &KnowledgeWrite) -> Result<KnownFile, String> {
        let req = self.http.post(format!("{BASE}/v1/knowledge/write")).json(k);
        self.call::<Result<KnownFile, String>>(req).await?
    }

    /// Adds a file of any kind to a knowledge folder, answering where it
    /// went, numbered when its name was taken.
    pub async fn file_add(&self, a: &FileAdd, bytes: Vec<u8>) -> Result<KnownFile, String> {
        let req = self
            .http
            .post(format!("{BASE}/v1/files/add"))
            .query(a)
            .body(bytes);
        self.call::<Result<KnownFile, String>>(req).await?
    }

    /// A file of a knowledge folder, whole: its bytes, or why not.
    pub async fn file_get(&self, g: &FileGet) -> Result<Vec<u8>, String> {
        let resp = self
            .http
            .post(format!("{BASE}/v1/files/get"))
            .json(g)
            .send()
            .await
            .map_err(|e| {
                format!(
                    "the broker at {} cannot be reached (is fella-broker running?): {}",
                    self.socket.display(),
                    e.without_url()
                )
            })?;
        let status = resp.status();
        let body = resp
            .bytes()
            .await
            .map_err(|e| format!("the broker's answer: {}", e.without_url()))?;
        if status.is_success() {
            Ok(body.to_vec())
        } else if status == reqwest::StatusCode::UNPROCESSABLE_ENTITY {
            Err(String::from_utf8_lossy(&body).into_owned())
        } else {
            Err(format!("the broker answered {status}"))
        }
    }

    /// What changed in a connection's place since a token: `changes`, each
    /// as its manifest keeps it, and `token` for next time.
    pub async fn changes(&self, c: &ChangesSince) -> Result<Value, String> {
        let req = self.http.post(format!("{BASE}/v1/changes")).json(c);
        self.call::<Result<Value, String>>(req).await?
    }

    /// Revokes a connection's tokens at its service, where it has a way to,
    /// and removes them from the store.
    pub async fn sign_out(
        &self,
        project_id: &str,
        connection: &str,
        connector: &str,
    ) -> Result<(), String> {
        let req = self.http.post(format!(
            "{BASE}/v1/sign-out/{project_id}/{connection}/{connector}"
        ));
        self.call::<Result<(), String>>(req).await?
    }

    /// Begins a person's sign-in to an MCP server.
    pub async fn mcp_sign_in_start(&self, s: &McpSignInStart) -> Result<SignInStarted, String> {
        let req = self.http.post(format!("{BASE}/v1/mcp/sign-in")).json(s);
        self.call::<Result<SignInStarted, String>>(req).await?
    }

    /// The tools an MCP server lists now, with the project's sign-in.
    pub async fn mcp_tools(&self, s: &McpServer) -> Result<Vec<agent_armory::mcp::Tool>, String> {
        let req = self.http.post(format!("{BASE}/v1/mcp/tools")).json(s);
        self.call::<Result<Vec<agent_armory::mcp::Tool>, String>>(req)
            .await?
    }

    /// Revokes an MCP server's sign-in where it can, and forgets it and the
    /// client registration.
    pub async fn mcp_forget(&self, s: &McpServer) -> Result<(), String> {
        let req = self.http.post(format!("{BASE}/v1/mcp/forget")).json(s);
        self.call::<Result<(), String>>(req).await?
    }

    pub async fn perform(&self, p: &Perform) -> Result<Value, String> {
        let req = self.http.post(format!("{BASE}/v1/perform")).json(p);
        self.call::<Result<Value, String>>(req).await?
    }

    /// One model call through the relay (RFC 0062, section 4b): `path`,
    /// one of [`RELAY_PATHS`], with `headers` of [`RELAY_HEADERS`] and the
    /// body. Answers the provider's reply as it comes, to be streamed on,
    /// or why the broker could not be reached.
    pub async fn relay(
        &self,
        path: &str,
        headers: &[(String, String)],
        body: Vec<u8>,
    ) -> Result<reqwest::Response, String> {
        let mut req = self.relay_http.post(format!("{BASE}/v1/relay/{path}"));
        for (name, value) in headers {
            req = req.header(name, value);
        }
        req.body(body).send().await.map_err(|e| {
            format!(
                "the broker at {} cannot be reached (is fella-broker running?): {}",
                self.socket.display(),
                e.without_url()
            )
        })
    }
}
