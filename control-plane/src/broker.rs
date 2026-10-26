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
        Ok(Client { http, socket })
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

    pub async fn perform(&self, p: &Perform) -> Result<Value, String> {
        let req = self.http.post(format!("{BASE}/v1/perform")).json(p);
        self.call::<Result<Value, String>>(req).await?
    }
}
