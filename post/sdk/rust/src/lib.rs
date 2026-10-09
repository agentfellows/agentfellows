//! Rust client for agent-post, a durable mailbox for AI agents.
//!
//! Every call is one request to the server's HTTP API (RFC 0002 in the
//! repository's `docs/`). **Not ready for use:** the API will change before
//! the first tagged release.
//!
//! ```no_run
//! # async fn example() -> Result<(), agent_post_client::Error> {
//! use agent_post_client::{Client, Send};
//!
//! let post = Client::new("http://127.0.0.1:7340", "ap_...");
//! post.put_address("planner-1").await?;
//! post.put_address("writer-2").await?;
//! post.send(&Send::new("release-notes-0.5", "planner-1", "writer-2", "request", "Draft the notes.")).await?;
//! for delivery in post.fetch("writer-2", None).await? {
//!     println!("{}: {}", delivery.message.sender, delivery.message.body);
//!     post.ack("writer-2", &[delivery.message.id]).await?;
//! }
//! # Ok(())
//! # }
//! ```

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// A client for one server and one key. Cloning is cheap: clones share
/// their connections.
#[derive(Clone)]
pub struct Client {
    base: String,
    key: String,
    http: reqwest::Client,
}

/// What can go wrong: the server answered with an error, or it could not be
/// reached or understood.
#[derive(Debug)]
pub enum Error {
    /// The server refused or failed the request. `code` is one of RFC 0002's
    /// error codes, such as `unknown_recipient`.
    Api {
        status: u16,
        code: String,
        message: String,
        /// For `rate_limited`: seconds until a retry can succeed.
        retry_after: Option<u64>,
    },
    /// No answer, or an answer that was not what the API promises.
    Transport(String),
}

impl Error {
    /// The API's error code, if the server answered with one.
    pub fn code(&self) -> Option<&str> {
        match self {
            Error::Api { code, .. } => Some(code),
            Error::Transport(_) => None,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Api {
                status,
                code,
                message,
                ..
            } => write!(f, "agent-post: {code} ({status}): {message}"),
            Error::Transport(e) => write!(f, "agent-post: {e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<reqwest::Error> for Error {
    fn from(e: reqwest::Error) -> Error {
        Error::Transport(e.to_string())
    }
}

/// A message as the server returns it.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Message {
    pub id: String,
    pub sender: String,
    pub recipient: String,
    pub thread: String,
    pub kind: String,
    pub body: String,
    pub in_reply_to: Option<String>,
    pub labels: Option<Map<String, Value>>,
    pub hops: i64,
    pub accepted_at: String,
    /// Whether `recipient` is a channel.
    pub to_channel: bool,
    /// For a post in a room: the room. `None` for any other message.
    #[serde(default)]
    pub room: Option<String>,
    /// For a post: the members it tagged.
    #[serde(default)]
    pub mentions: Option<Vec<String>>,
}

/// One message in one inbox, with its state: `delivered`, `read` or
/// `acknowledged`.
#[derive(Clone, Debug, Deserialize)]
pub struct Delivery {
    pub message: Message,
    pub state: String,
    pub delivered_at: String,
    pub read_at: Option<String>,
    pub acknowledged_at: Option<String>,
}

/// A delivery of a message, as [`Client::message`] lists them.
#[derive(Clone, Debug, Deserialize)]
pub struct Recipient {
    pub address: String,
    pub state: String,
    pub delivered_at: String,
    pub read_at: Option<String>,
    pub acknowledged_at: Option<String>,
}

/// An address and how much mail waits for it.
#[derive(Clone, Debug, Deserialize)]
pub struct AddressInfo {
    pub address: String,
    pub created_at: String,
    pub unread: i64,
    pub unacknowledged: i64,
}

/// A namespace's limits (RFC 0003).
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Limits {
    pub hop_limit: i64,
    pub sender_per_minute: i64,
    pub pair_per_minute: i64,
    pub thread_per_minute: i64,
    pub wake_window_ms: i64,
    #[serde(default)]
    pub room_per_minute: i64,
    #[serde(default)]
    pub mentions_per_post: i64,
}

/// A wake: an address has mail. `deliveries` is how many it covers.
#[derive(Clone, Debug, Deserialize)]
pub struct Wake {
    pub id: i64,
    pub address: String,
    pub deliveries: i64,
    pub opened_at: String,
    pub emitted_at: String,
}

/// A namespace's hook and wake URLs and its signing secret (RFC 0004).
#[derive(Clone, Debug, Deserialize)]
pub struct Hooks {
    pub hook_url: Option<String>,
    pub wake_url: Option<String>,
    pub signing_secret: Option<String>,
}

/// What a namespace has used: messages accepted, deliveries made, wakes
/// emitted.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
pub struct Usage {
    pub messages: i64,
    pub deliveries: i64,
    pub wakes: i64,
}

/// A key, as a listing shows it: never the key itself.
#[derive(Clone, Debug, Deserialize)]
pub struct KeyInfo {
    /// The first 16 characters of the key's hash: how to name it to revoke it.
    pub id: String,
    pub name: String,
    pub address: Option<String>,
    pub created_at: String,
    pub revoked_at: Option<String>,
}

/// A room: a team's notice board (RFC 0008).
#[derive(Clone, Debug, Deserialize)]
pub struct RoomInfo {
    pub name: String,
    pub topic: String,
    pub created_at: String,
    pub members: Vec<String>,
    /// Posts in the room, in all.
    pub posts: i64,
    /// Posts the reader has not read, when a reader was named.
    pub unread: Option<i64>,
}

/// A post to a room. Build one with [`Post::new`]; tag members with
/// [`Post::mention`] to put it in their inboxes and wake them.
#[derive(Clone, Debug, Serialize)]
pub struct Post {
    pub dedup_key: String,
    pub sender: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mentions: Vec<String>,
}

impl Post {
    pub fn new(dedup_key: &str, sender: &str, body: &str) -> Post {
        Post {
            dedup_key: dedup_key.to_string(),
            sender: sender.to_string(),
            body: body.to_string(),
            kind: None,
            thread: None,
            in_reply_to: None,
            mentions: Vec::new(),
        }
    }

    pub fn mention(mut self, address: &str) -> Post {
        self.mentions.push(address.to_string());
        self
    }

    pub fn thread(mut self, thread: &str) -> Post {
        self.thread = Some(thread.to_string());
        self
    }

    pub fn in_reply_to(mut self, id: &str) -> Post {
        self.in_reply_to = Some(id.to_string());
        self
    }
}

/// A channel and its members.
#[derive(Clone, Debug, Deserialize)]
pub struct ChannelInfo {
    pub name: String,
    pub created_at: String,
    pub members: Vec<String>,
}

/// What a send returned: the message, and whether it had been sent before
/// with the same deduplication key.
#[derive(Clone, Debug, Deserialize)]
pub struct Sent {
    pub message: Message,
    pub duplicate: bool,
}

/// A message to send. Build one with [`Send::new`], then set what else it
/// needs.
#[derive(Clone, Debug, Serialize)]
pub struct Send {
    pub dedup_key: String,
    pub sender: String,
    pub recipient: String,
    pub kind: String,
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_reply_to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub labels: Option<Map<String, Value>>,
}

impl Send {
    /// A message with its required fields. The deduplication key makes a
    /// retried send harmless: choose one that names this message, not this
    /// attempt.
    pub fn new(dedup_key: &str, sender: &str, recipient: &str, kind: &str, body: &str) -> Send {
        Send {
            dedup_key: dedup_key.to_string(),
            sender: sender.to_string(),
            recipient: recipient.to_string(),
            kind: kind.to_string(),
            body: body.to_string(),
            thread: None,
            in_reply_to: None,
            labels: None,
        }
    }

    pub fn thread(mut self, thread: &str) -> Send {
        self.thread = Some(thread.to_string());
        self
    }

    pub fn in_reply_to(mut self, id: &str) -> Send {
        self.in_reply_to = Some(id.to_string());
        self
    }

    pub fn labels(mut self, labels: Map<String, Value>) -> Send {
        self.labels = Some(labels);
        self
    }
}

impl Client {
    /// A client for the server at `base` (such as `http://127.0.0.1:7340`),
    /// using `key` for every request.
    pub fn new(base: &str, key: &str) -> Client {
        Client {
            base: base.trim_end_matches('/').to_string(),
            key: key.to_string(),
            http: reqwest::Client::new(),
        }
    }

    /// Whether the server is up. Needs no key.
    pub async fn health(&self) -> Result<(), Error> {
        let response = self
            .http
            .get(format!("{}/v1/health", self.base))
            .send()
            .await?;
        answer::<Value>(response).await.map(|_| ())
    }

    /// Creates an address. Returns whether it was new.
    pub async fn put_address(&self, address: &str) -> Result<bool, Error> {
        let v: Value = self
            .call(
                reqwest::Method::PUT,
                &format!("/v1/addresses/{address}"),
                None,
            )
            .await?;
        Ok(v["created"].as_bool().unwrap_or(false))
    }

    pub async fn addresses(&self) -> Result<Vec<AddressInfo>, Error> {
        let v: Value = self
            .call(reqwest::Method::GET, "/v1/addresses", None)
            .await?;
        field(v, "addresses")
    }

    /// Creates a channel. Returns whether it was new. Channels and addresses
    /// share names: a name either has is refused with `name_taken`.
    pub async fn put_channel(&self, name: &str) -> Result<bool, Error> {
        let v: Value = self
            .call(reqwest::Method::PUT, &format!("/v1/channels/{name}"), None)
            .await?;
        Ok(v["created"].as_bool().unwrap_or(false))
    }

    pub async fn channels(&self) -> Result<Vec<ChannelInfo>, Error> {
        let v: Value = self
            .call(reqwest::Method::GET, "/v1/channels", None)
            .await?;
        field(v, "channels")
    }

    pub async fn channel(&self, name: &str) -> Result<ChannelInfo, Error> {
        let v: Value = self
            .call(reqwest::Method::GET, &format!("/v1/channels/{name}"), None)
            .await?;
        field(v, "channel")
    }

    /// Adds an address to a channel. It receives what is sent from now on.
    pub async fn add_member(&self, channel: &str, address: &str) -> Result<bool, Error> {
        let path = format!("/v1/channels/{channel}/members/{address}");
        let v: Value = self.call(reqwest::Method::PUT, &path, None).await?;
        Ok(v["added"].as_bool().unwrap_or(false))
    }

    pub async fn remove_member(&self, channel: &str, address: &str) -> Result<bool, Error> {
        let path = format!("/v1/channels/{channel}/members/{address}");
        let v: Value = self.call(reqwest::Method::DELETE, &path, None).await?;
        Ok(v["removed"].as_bool().unwrap_or(false))
    }

    /// A thread's messages, in the order they were accepted.
    pub async fn thread(&self, thread: &str, limit: Option<i64>) -> Result<Vec<Message>, Error> {
        let path = format!("/v1/threads/{thread}?limit={}", limit.unwrap_or(50));
        let v: Value = self.call(reqwest::Method::GET, &path, None).await?;
        field(v, "messages")
    }

    pub async fn limits(&self) -> Result<Limits, Error> {
        let v: Value = self.call(reqwest::Method::GET, "/v1/limits", None).await?;
        field(v, "limits")
    }

    /// Sets the namespace's limits, all of them, and returns what was set.
    pub async fn set_limits(&self, limits: &Limits) -> Result<Limits, Error> {
        let body = serde_json::to_value(limits).map_err(|e| Error::Transport(e.to_string()))?;
        let v: Value = self
            .call(reqwest::Method::PUT, "/v1/limits", Some(body))
            .await?;
        field(v, "limits")
    }

    /// Wakes emitted after the wake with id `after`, oldest first. Poll with
    /// the last id seen; 0 for all.
    pub async fn wakes(&self, after: i64, limit: Option<i64>) -> Result<Vec<Wake>, Error> {
        let path = format!("/v1/wakes?after={after}&limit={}", limit.unwrap_or(50));
        let v: Value = self.call(reqwest::Method::GET, &path, None).await?;
        field(v, "wakes")
    }

    /// The namespace's hook and wake URLs and signing secret. Needs a
    /// namespace key.
    pub async fn hooks(&self) -> Result<Hooks, Error> {
        let v: Value = self.call(reqwest::Method::GET, "/v1/hooks", None).await?;
        field(v, "hooks")
    }

    /// Sets both URLs; `None` turns one off.
    pub async fn set_hooks(
        &self,
        hook_url: Option<&str>,
        wake_url: Option<&str>,
    ) -> Result<Hooks, Error> {
        let body = json!({ "hook_url": hook_url, "wake_url": wake_url });
        let v: Value = self
            .call(reqwest::Method::PUT, "/v1/hooks", Some(body))
            .await?;
        field(v, "hooks")
    }

    /// What the namespace has used, in all, or since an RFC 3339 time.
    /// Needs a namespace key.
    pub async fn usage(&self, since: Option<&str>) -> Result<Usage, Error> {
        let path = match since {
            Some(t) => format!("/v1/usage?since={t}"),
            None => "/v1/usage".to_string(),
        };
        let v: Value = self.call(reqwest::Method::GET, &path, None).await?;
        field(v, "usage")
    }

    /// The namespace's keys, revoked ones included. Needs a namespace key.
    pub async fn keys(&self) -> Result<Vec<KeyInfo>, Error> {
        let v: Value = self.call(reqwest::Method::GET, "/v1/keys", None).await?;
        field(v, "keys")
    }

    /// Revokes a key by its id: every request with it is refused from now
    /// on. Returns whether a key that was still good was revoked.
    pub async fn revoke_key(&self, id: &str) -> Result<bool, Error> {
        let v: Value = self
            .call(reqwest::Method::DELETE, &format!("/v1/keys/{id}"), None)
            .await?;
        Ok(v["revoked"].as_bool().unwrap_or(false))
    }

    /// Makes a key good for one address only, for an agent that connects
    /// directly (RFC 0004). It is shown only now.
    pub async fn create_key(&self, address: &str) -> Result<String, Error> {
        let v: Value = self
            .call(
                reqwest::Method::POST,
                "/v1/keys",
                Some(json!({ "address": address })),
            )
            .await?;
        field(v, "key")
    }

    /// Creates a room, or sets its topic. Returns whether it was new.
    pub async fn put_room(&self, name: &str, topic: Option<&str>) -> Result<bool, Error> {
        let body = topic.map(|t| json!({ "topic": t }));
        let v: Value = self
            .call(reqwest::Method::PUT, &format!("/v1/rooms/{name}"), body)
            .await?;
        Ok(v["created"].as_bool().unwrap_or(false))
    }

    /// The rooms this key can see; with `reader`, how many posts that member
    /// has not read in each. A key for one address reads as itself.
    pub async fn rooms(&self, reader: Option<&str>) -> Result<Vec<RoomInfo>, Error> {
        let path = match reader {
            Some(r) => format!("/v1/rooms?as={r}"),
            None => "/v1/rooms".to_string(),
        };
        let v: Value = self.call(reqwest::Method::GET, &path, None).await?;
        field(v, "rooms")
    }

    pub async fn room(&self, name: &str) -> Result<RoomInfo, Error> {
        let v: Value = self
            .call(reqwest::Method::GET, &format!("/v1/rooms/{name}"), None)
            .await?;
        field(v, "room")
    }

    /// Adds a member, who can then read the room's whole history.
    pub async fn add_room_member(&self, room: &str, address: &str) -> Result<bool, Error> {
        let path = format!("/v1/rooms/{room}/members/{address}");
        let v: Value = self.call(reqwest::Method::PUT, &path, None).await?;
        Ok(v["added"].as_bool().unwrap_or(false))
    }

    pub async fn remove_room_member(&self, room: &str, address: &str) -> Result<bool, Error> {
        let path = format!("/v1/rooms/{room}/members/{address}");
        let v: Value = self.call(reqwest::Method::DELETE, &path, None).await?;
        Ok(v["removed"].as_bool().unwrap_or(false))
    }

    /// Posts to a room. It wakes only the members it tags.
    pub async fn post(&self, room: &str, post: &Post) -> Result<Sent, Error> {
        let body = serde_json::to_value(post).map_err(|e| Error::Transport(e.to_string()))?;
        let mut v: Value = self
            .call(
                reqwest::Method::POST,
                &format!("/v1/rooms/{room}/posts"),
                Some(body),
            )
            .await?;
        Ok(Sent {
            message: serde_json::from_value(v["post"].take())
                .map_err(|e| Error::Transport(e.to_string()))?,
            duplicate: v["duplicate"].as_bool().unwrap_or(false),
        })
    }

    /// The room's posts after `after` (a post's id), oldest first.
    pub async fn posts(
        &self,
        room: &str,
        after: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<Message>, Error> {
        let mut path = format!("/v1/rooms/{room}/posts?limit={}", limit.unwrap_or(50));
        if let Some(after) = after {
            path.push_str(&format!("&after={after}"));
        }
        let v: Value = self.call(reqwest::Method::GET, &path, None).await?;
        field(v, "posts")
    }

    /// Marks a room read up to a post, for `reader`. Returns how many posts
    /// it has still not read.
    pub async fn mark_read(&self, room: &str, reader: &str, up_to: &str) -> Result<i64, Error> {
        let body = json!({ "as": reader, "up_to": up_to });
        let v: Value = self
            .call(
                reqwest::Method::POST,
                &format!("/v1/rooms/{room}/read"),
                Some(body),
            )
            .await?;
        Ok(v["unread"].as_i64().unwrap_or(0))
    }

    /// Sends a message to an address, or to a channel: then each member but
    /// the sender gets a delivery of its own.
    pub async fn send(&self, message: &Send) -> Result<Sent, Error> {
        let body = serde_json::to_value(message).map_err(|e| Error::Transport(e.to_string()))?;
        self.call(reqwest::Method::POST, "/v1/messages", Some(body))
            .await
    }

    /// A message, with every delivery of it.
    pub async fn message(&self, id: &str) -> Result<(Message, Vec<Recipient>), Error> {
        let v: Value = self
            .call(reqwest::Method::GET, &format!("/v1/messages/{id}"), None)
            .await?;
        let message = field(v.clone(), "message")?;
        Ok((message, field(v, "deliveries")?))
    }

    /// Takes the address's new mail, oldest first, and marks it read. A run
    /// calls this at its start. `limit` defaults to 50.
    pub async fn fetch(&self, address: &str, limit: Option<i64>) -> Result<Vec<Delivery>, Error> {
        let body = json!({ "limit": limit.unwrap_or(50) });
        let path = format!("/v1/addresses/{address}/inbox/fetch");
        let v: Value = self.call(reqwest::Method::POST, &path, Some(body)).await?;
        field(v, "deliveries")
    }

    /// Lists the inbox without changing it. `state` is `delivered`, `read`,
    /// `acknowledged`, or `None` for all three.
    pub async fn inbox(
        &self,
        address: &str,
        state: Option<&str>,
        limit: Option<i64>,
    ) -> Result<Vec<Delivery>, Error> {
        let mut path = format!(
            "/v1/addresses/{address}/inbox?limit={}",
            limit.unwrap_or(50)
        );
        if let Some(state) = state {
            path.push_str(&format!("&state={state}"));
        }
        let v: Value = self.call(reqwest::Method::GET, &path, None).await?;
        field(v, "deliveries")
    }

    /// Marks deliveries acknowledged. Returns how many changed; repeating
    /// it is harmless.
    ///
    /// `ids` can be `&[String]` or `&[&str]`: `AsRef<str>` accepts either.
    pub async fn ack<S: AsRef<str>>(&self, address: &str, ids: &[S]) -> Result<u64, Error> {
        let ids: Vec<&str> = ids.iter().map(|id| id.as_ref()).collect();
        let path = format!("/v1/addresses/{address}/inbox/ack");
        let v: Value = self
            .call(reqwest::Method::POST, &path, Some(json!({ "ids": ids })))
            .await?;
        Ok(v["acknowledged"].as_u64().unwrap_or(0))
    }

    async fn call<T: for<'de> Deserialize<'de>>(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, Error> {
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .bearer_auth(&self.key);
        if let Some(body) = body {
            request = request.json(&body);
        }
        answer(request.send().await?).await
    }
}

/// Reads an answer: the value on success, the API's error otherwise.
async fn answer<T: for<'de> Deserialize<'de>>(response: reqwest::Response) -> Result<T, Error> {
    let status = response.status();
    let text = response.text().await?;
    if status.is_success() {
        return serde_json::from_str(&text).map_err(|e| Error::Transport(format!("answer: {e}")));
    }
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    Err(Error::Api {
        status: status.as_u16(),
        code: v["error"]["code"].as_str().unwrap_or("unknown").to_string(),
        message: v["error"]["message"].as_str().unwrap_or(&text).to_string(),
        retry_after: v["error"]["retry_after"].as_u64(),
    })
}

/// One field of an answer, as a typed value.
fn field<T: for<'de> Deserialize<'de>>(mut v: Value, name: &str) -> Result<T, Error> {
    serde_json::from_value(v[name].take())
        .map_err(|e| Error::Transport(format!("answer's {name}: {e}")))
}
