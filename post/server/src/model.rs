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
    /// For a post in a room (RFC 0008): the room, which is also the
    /// recipient. `null` for any other message.
    pub room: Option<String>,
    /// For a post: the members it tagged, who each got a delivery.
    pub mentions: Option<Vec<String>>,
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

/// Who a request is from: a key's namespace, and its address if the key is
/// good for one address only (RFC 0004).
#[derive(Clone, Debug, PartialEq)]
pub struct Caller {
    pub namespace: String,
    pub address: Option<String>,
}

/// A namespace's hook and wake URLs and the secret its calls are signed
/// with (RFC 0004).
#[derive(Clone, Debug, Serialize)]
pub struct HookSettings {
    pub hook_url: Option<String>,
    pub wake_url: Option<String>,
    pub signing_secret: Option<String>,
}

/// A change to the hook and wake URLs. `null` turns one off; leaving a field
/// out keeps it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HookUpdate {
    #[serde(default, with = "double_option")]
    pub hook_url: Option<Option<String>>,
    #[serde(default, with = "double_option")]
    pub wake_url: Option<Option<String>>,
}

/// Tells "left out" (`None`) from "set to null" (`Some(None)`): serde reads
/// a present `null` as `Some(None)` only through a function like this.
mod double_option {
    use serde::{Deserialize, Deserializer};

    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Option<String>>, D::Error> {
        Option::<String>::deserialize(d).map(Some)
    }
}

/// A namespace's limits (RFC 0003).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Limits {
    /// The highest hop count a message may have.
    pub hop_limit: i64,
    /// Messages per sender in any 60 seconds.
    pub sender_per_minute: i64,
    /// Messages from one sender to one recipient in any 60 seconds.
    pub pair_per_minute: i64,
    /// Messages in one thread in any 60 seconds.
    pub thread_per_minute: i64,
    /// How long a wake waits after its first delivery for more to join it.
    pub wake_window_ms: i64,
    /// Posts in one room in any 60 seconds (RFC 0008).
    pub room_per_minute: i64,
    /// The most members one post may tag.
    pub mentions_per_post: i64,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            hop_limit: 20,
            sender_per_minute: 120,
            pair_per_minute: 30,
            thread_per_minute: 60,
            wake_window_ms: 2000,
            room_per_minute: 60,
            mentions_per_post: 5,
        }
    }
}

/// A change to some of a namespace's limits.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LimitsUpdate {
    pub hop_limit: Option<i64>,
    pub sender_per_minute: Option<i64>,
    pub pair_per_minute: Option<i64>,
    pub thread_per_minute: Option<i64>,
    pub wake_window_ms: Option<i64>,
    pub room_per_minute: Option<i64>,
    pub mentions_per_post: Option<i64>,
}

impl Limits {
    /// These limits with `update` applied, if every value is allowed.
    pub fn with(self, update: &LimitsUpdate) -> Result<Limits, Error> {
        let pick = |name: &str, new: Option<i64>, old: i64, min: i64, max: i64| match new {
            None => Ok(old),
            Some(n) if (min..=max).contains(&n) => Ok(n),
            Some(n) => Err(Error::Invalid(format!("{name} {n}: use {min} to {max}"))),
        };
        Ok(Limits {
            hop_limit: pick("hop_limit", update.hop_limit, self.hop_limit, 1, 1_000_000)?,
            sender_per_minute: pick(
                "sender_per_minute",
                update.sender_per_minute,
                self.sender_per_minute,
                1,
                1_000_000,
            )?,
            pair_per_minute: pick(
                "pair_per_minute",
                update.pair_per_minute,
                self.pair_per_minute,
                1,
                1_000_000,
            )?,
            thread_per_minute: pick(
                "thread_per_minute",
                update.thread_per_minute,
                self.thread_per_minute,
                1,
                1_000_000,
            )?,
            wake_window_ms: pick(
                "wake_window_ms",
                update.wake_window_ms,
                self.wake_window_ms,
                100,
                600_000,
            )?,
            room_per_minute: pick(
                "room_per_minute",
                update.room_per_minute,
                self.room_per_minute,
                1,
                1_000_000,
            )?,
            mentions_per_post: pick(
                "mentions_per_post",
                update.mentions_per_post,
                self.mentions_per_post,
                1,
                100,
            )?,
        })
    }
}

/// What a namespace has used: counted from its records (ADR 0006).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Usage {
    /// Messages accepted.
    pub messages: i64,
    /// Deliveries made: one per recipient of each message.
    pub deliveries: i64,
    /// Wakes emitted.
    pub wakes: i64,
}

/// A wake that has been emitted: an address has mail (RFC 0003).
#[derive(Clone, Debug, Serialize)]
pub struct Wake {
    pub id: i64,
    pub address: String,
    /// How many deliveries the wake covers.
    pub deliveries: i64,
    pub opened_at: String,
    pub emitted_at: String,
}

/// A key, as a listing shows it: never the key itself, which is shown only
/// when it is made.
#[derive(Clone, Debug, Serialize)]
pub struct KeyInfo {
    /// The first 16 characters of the key's SHA-256 hash, in hex: enough to
    /// name it, useless to sign in with.
    pub id: String,
    pub name: String,
    /// For a key good for one address only.
    pub address: Option<String>,
    pub created_at: String,
    pub revoked_at: Option<String>,
}

/// A room (RFC 0008): a team's notice board.
#[derive(Clone, Debug, Serialize)]
pub struct RoomInfo {
    pub name: String,
    pub topic: String,
    pub created_at: String,
    pub members: Vec<String>,
    /// Posts in the room, in all.
    pub posts: i64,
    /// Posts the reader has not read, when the call names a reader.
    pub unread: Option<i64>,
}

/// A post to a room, as the caller writes it.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewPost {
    pub dedup_key: String,
    pub sender: String,
    pub body: String,
    pub kind: Option<String>,
    pub thread: Option<String>,
    pub in_reply_to: Option<String>,
    pub labels: Option<Map<String, Value>>,
    /// Members to tag: each gets the post in its inbox, and a wake.
    pub mentions: Option<Vec<String>>,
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
    time_from_now(0)
}

/// The time `ms` milliseconds from now (back in time if negative), written
/// as the API writes times. Written this way, times sort as text in time
/// order, which lets SQL compare them.
pub fn time_from_now(ms: i64) -> String {
    let at = jiff::Timestamp::now()
        .checked_add(jiff::SignedDuration::from_millis(ms))
        .unwrap_or(jiff::Timestamp::now());
    format_time(at)
}

/// A time as the API writes it: UTC, to the millisecond.
pub fn format_time(at: jiff::Timestamp) -> String {
    at.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

/// Milliseconds from now until `time` (negative if it has passed), for a
/// time the API wrote.
pub fn millis_until(time: &str) -> i64 {
    match time.parse::<jiff::Timestamp>() {
        Ok(t) => t.duration_since(jiff::Timestamp::now()).as_millis() as i64,
        Err(_) => 0,
    }
}

/// A new identifier with a prefix such as `msg_`, `th_` or `mcp_`, then a time-ordered UUID.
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
