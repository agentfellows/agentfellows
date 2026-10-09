//! Messages and deliveries (RFC 0001), as stored and as sent on the wire
//! (RFC 0002), and the rules a request must meet.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::Error;

/// A message, as the API returns it.
#[derive(Clone, Debug, Serialize)]
pub struct Message {
    pub id: String,
    pub sender: String,
    pub recipient: String,
    pub thread: String,
    pub kind: String,
    pub body: String,
    pub in_reply_to: Option<String>,
    /// Opaque: stored and returned unchanged. `null` when none were set.
    pub labels: Option<Map<String, Value>>,
    /// How many replies led to this message. Computed by the server.
    pub hops: i64,
    /// Whether `recipient` is a channel: then every member but the sender
    /// got a delivery of its own.
    pub to_channel: bool,
    pub accepted_at: String,
}

/// Where a delivery is in its life.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Delivered,
    Read,
    Acknowledged,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Delivered => "delivered",
            State::Read => "read",
            State::Acknowledged => "acknowledged",
        }
    }

    pub fn parse(s: &str) -> Option<State> {
        match s {
            "delivered" => Some(State::Delivered),
            "read" => Some(State::Read),
            "acknowledged" => Some(State::Acknowledged),
            _ => None,
        }
    }
}

/// One message in one inbox.
#[derive(Clone, Debug, Serialize)]
pub struct Delivery {
    pub message: Message,
    pub state: State,
    pub delivered_at: String,
    pub read_at: Option<String>,
    pub acknowledged_at: Option<String>,
}

/// A delivery's state, without the message, for a message's own view.
#[derive(Clone, Debug, Serialize)]
pub struct Recipient {
    pub address: String,
    pub state: State,
    pub delivered_at: String,
    pub read_at: Option<String>,
    pub acknowledged_at: Option<String>,
}

/// An address and how much mail waits for it.
#[derive(Clone, Debug, Serialize)]
pub struct AddressInfo {
    pub address: String,
    pub created_at: String,
    /// Deliveries not yet fetched.
    pub unread: i64,
    /// Deliveries not yet acknowledged, fetched or not.
    pub unacknowledged: i64,
}

/// A channel and its members.
#[derive(Clone, Debug, Serialize)]
pub struct ChannelInfo {
    pub name: String,
    pub created_at: String,
    pub members: Vec<String>,
}

/// A send, as the caller writes it. `deny_unknown_fields` refuses a field
/// this version does not know, so a misspelt one is not silently dropped.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewMessage {
    pub dedup_key: String,
    pub sender: String,
    pub recipient: String,
    pub kind: String,
    pub body: String,
    pub thread: Option<String>,
    pub in_reply_to: Option<String>,
    pub labels: Option<Map<String, Value>>,
}

pub const MAX_BODY: usize = 64 * 1024;
pub const MAX_LABELS: usize = 4 * 1024;

impl NewMessage {
    pub fn validate(&self) -> Result<(), Error> {
        length("dedup_key", &self.dedup_key, 200)?;
        address(&self.sender)?;
        address(&self.recipient)?;
        length("kind", &self.kind, 64)?;
        if self.body.len() > MAX_BODY {
            return Err(Error::Invalid(format!("body is over {MAX_BODY} bytes")));
        }
        if let Some(thread) = &self.thread {
            length("thread", thread, 200)?;
        }
        if let Some(labels) = &self.labels {
            let size = serde_json::to_string(labels)
                .map(|s| s.len())
                .unwrap_or(usize::MAX);
            if size > MAX_LABELS {
                return Err(Error::Invalid(format!(
                    "labels are over {MAX_LABELS} bytes"
                )));
            }
        }
        Ok(())
    }
}

/// An address: 1 to 128 characters from `A-Z a-z 0-9 . _ : -`, so it can sit
/// in a URL path as it is.
pub fn address(a: &str) -> Result<(), Error> {
    let ok = !a.is_empty()
        && a.len() <= 128
        && a.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | ':' | '-'));
    if ok {
        Ok(())
    } else {
        Err(Error::Invalid(format!(
            "address {a:?}: use 1 to 128 characters from A-Z a-z 0-9 . _ : -"
        )))
    }
}

fn length(field: &str, value: &str, max: usize) -> Result<(), Error> {
    if value.trim().is_empty() || value.chars().count() > max {
        return Err(Error::Invalid(format!(
            "{field} must be 1 to {max} characters"
        )));
    }
    Ok(())
}

/// The current time as the API writes it: RFC 3339, UTC, milliseconds.
pub fn now() -> String {
    jiff::Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// A new identifier with a prefix: `msg_` or `th_`, then a time-ordered UUID.
pub fn new_id(prefix: &str) -> String {
    format!("{prefix}{}", uuid::Uuid::now_v7().simple())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        for good in ["writer-2", "repo:acme.api", "A_b.c:d-e", &"a".repeat(128)] {
            assert!(address(good).is_ok(), "{good}");
        }
        for bad in ["", "has space", "a/b", "é", &"a".repeat(129)] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn times_have_milliseconds_and_a_z() {
        let t = now();
        assert_eq!(t.len(), "2026-10-09T10:15:00.123Z".len(), "{t}");
        assert!(t.ends_with('Z'));
    }

    #[test]
    fn ids_are_prefixed_and_ordered() {
        let a = new_id("msg_");
        let b = new_id("msg_");
        assert!(a.starts_with("msg_") && a.len() == 36);
        assert!(a < b, "time-ordered");
    }
}
