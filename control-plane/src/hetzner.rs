//! Hetzner Cloud's API, the calls a pool of sandbox hosts needs (RFC 0062,
//! section 4a): reserve an address, create a server with it, list the
//! pool's servers by label, delete them, and read a server type's price.
//! Its requests carry the operator's token, which only this module sends.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::error::Error;

/// Hetzner Cloud's API, unless a test names a stand-in.
pub const API: &str = "https://api.hetzner.cloud/v1";

/// A client of Hetzner Cloud's API for one project.
#[derive(Clone)]
pub struct Hetzner {
    http: reqwest::Client,
    base: String,
    token: String,
}

/// One server, as listed.
#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub id: i64,
    pub name: String,
    /// Its public IPv4 address.
    pub ip: String,
    /// When Hetzner made it, in RFC 3339.
    pub created: String,
}

/// An address reserved before its server is made.
#[derive(Clone, Debug, PartialEq)]
pub struct Address {
    pub id: i64,
    pub ip: String,
}

/// What a server is made with.
pub struct NewServer<'a> {
    pub name: &'a str,
    pub server_type: &'a str,
    pub image: &'a str,
    pub location: &'a str,
    pub address: i64,
    /// The label key and value the pool finds its servers by.
    pub label: (&'a str, &'a str),
    pub user_data: &'a str,
    /// The names of SSH keys in the project put on the server, for an
    /// operator to look inside it; none for no way in. With none, Hetzner
    /// mails the project's owner a root password instead.
    pub ssh_keys: &'a [String],
}

/// Hetzner's error body.
#[derive(Deserialize)]
struct Refusal {
    error: RefusalBody,
}

#[derive(Deserialize)]
struct RefusalBody {
    code: String,
    message: String,
}

impl Hetzner {
    pub fn new(base: &str, token: &str) -> Hetzner {
        Hetzner {
            http: reqwest::Client::new(),
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
        }
    }

    /// Sends a request and answers its JSON, or Hetzner's refusal as an
    /// error naming its code, such as `resource_unavailable`.
    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, Error> {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.token);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let answer = req
            .send()
            .await
            .map_err(|e| Error::Invalid(format!("Hetzner Cloud did not answer: {e}")))?;
        let status = answer.status();
        let text = answer.text().await.unwrap_or_default();
        if !status.is_success() {
            let why = serde_json::from_str::<Refusal>(&text)
                .map(|r| format!("{}: {}", r.error.code, r.error.message))
                .unwrap_or_else(|_| format!("{status}"));
            return Err(Error::Invalid(format!("Hetzner Cloud refused: {why}")));
        }
        if text.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text)
            .map_err(|e| Error::Invalid(format!("Hetzner Cloud's answer: {e}")))
    }

    /// Reserves an IPv4 address in `location`, deleted with the server it
    /// is given to.
    pub async fn reserve_address(
        &self,
        name: &str,
        location: &str,
        label: (&str, &str),
    ) -> Result<Address, Error> {
        let answer = self
            .call(
                reqwest::Method::POST,
                "/primary_ips",
                Some(json!({
                    "name": name, "type": "ipv4", "assignee_type": "server",
                    "location": location, "auto_delete": true,
                    "labels": { label.0: label.1 },
                })),
            )
            .await?;
        let ip = &answer["primary_ip"];
        Ok(Address {
            id: ip["id"].as_i64().unwrap_or_default(),
            ip: ip["ip"].as_str().unwrap_or_default().to_string(),
        })
    }

    /// Releases an address that no server took.
    pub async fn release_address(&self, id: i64) -> Result<(), Error> {
        self.call(reqwest::Method::DELETE, &format!("/primary_ips/{id}"), None)
            .await
            .map(|_| ())
    }

    /// Makes a server with the reserved address and no IPv6, started at once.
    pub async fn create_server(&self, s: &NewServer<'_>) -> Result<i64, Error> {
        let answer = self
            .call(
                reqwest::Method::POST,
                "/servers",
                Some(json!({
                    "name": s.name, "server_type": s.server_type, "image": s.image,
                    "location": s.location, "labels": { s.label.0: s.label.1 },
                    "user_data": s.user_data, "start_after_create": true,
                    "ssh_keys": s.ssh_keys,
                    "public_net": { "enable_ipv4": true, "ipv4": s.address, "enable_ipv6": false },
                })),
            )
            .await?;
        Ok(answer["server"]["id"].as_i64().unwrap_or_default())
    }

    /// Deletes a server; its address goes with it.
    pub async fn delete_server(&self, id: i64) -> Result<(), Error> {
        self.call(reqwest::Method::DELETE, &format!("/servers/{id}"), None)
            .await
            .map(|_| ())
    }

    /// The servers labelled `key=value`.
    pub async fn servers(&self, key: &str, value: &str) -> Result<Vec<Server>, Error> {
        let answer = self
            .call(
                reqwest::Method::GET,
                &format!("/servers?label_selector={key}%3D{value}&per_page=50"),
                None,
            )
            .await?;
        Ok(answer["servers"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|s| Server {
                id: s["id"].as_i64().unwrap_or_default(),
                name: s["name"].as_str().unwrap_or_default().to_string(),
                ip: s["public_net"]["ipv4"]["ip"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string(),
                created: s["created"].as_str().unwrap_or_default().to_string(),
            })
            .collect())
    }

    /// A server type's price an hour in `location`, gross, in its currency;
    /// none when Hetzner does not say.
    pub async fn hourly_price(
        &self,
        server_type: &str,
        location: &str,
    ) -> Result<Option<f64>, Error> {
        let answer = self
            .call(
                reqwest::Method::GET,
                &format!("/server_types?name={server_type}"),
                None,
            )
            .await?;
        let prices = answer["server_types"][0]["prices"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        Ok(prices
            .iter()
            .find(|p| p["location"] == location)
            .and_then(|p| p["price_hourly"]["gross"].as_str())
            .and_then(|s| s.parse().ok()))
    }
}
