//! Messages: send, read, acknowledge (RFC 0001).

use serde_json::{Map, Value};

use super::Store;
use super::addresses::known_address;
use super::channels::{is_channel, members};
use super::db::{Db, Row, params};
use super::limits::{self, check_rates, check_room_rate, thread_hops};
use super::wakes::join_wake;
use crate::Error;
use crate::model::{Delivery, Message, NewMessage, Recipient, State, new_id, now};

/// What a send did, or would do: the message, whether it repeated an
/// accepted key, and to whom it went.
pub(super) type Sent = (Message, bool, Vec<String>);

impl Store {
    /// Sends a message (RFC 0001): stored with its deliveries in one
    /// transaction, or, if the deduplication key was used, the first message
    /// returned and nothing stored. Returns the message and whether it was a
    /// duplicate.
    pub async fn send(&self, ns: &str, m: NewMessage) -> Result<(Message, bool), Error> {
        m.validate()?;
        let ns = ns.to_string();
        let (message, duplicate, _) = self
            .with(move |db| db.transaction(|db| send(db, &ns, m)))
            .await?;
        Ok((message, duplicate))
    }

    /// Runs every check a send makes, and stores nothing: what would be sent,
    /// to whom, or the first message if the key was used. The pre-delivery
    /// hook (RFC 0004) is asked about this, outside any transaction, before
    /// the real send checks again and stores it.
    pub async fn try_send(&self, ns: &str, m: NewMessage) -> Result<Sent, Error> {
        m.validate()?;
        let ns = ns.to_string();
        self.with(move |db| db.trial(|db| send(db, &ns, m))).await
    }

    /// One message, with every delivery of it. With a `viewer` (a key for
    /// one address), only a message that address sent or received.
    pub async fn message(
        &self,
        ns: &str,
        id: &str,
        viewer: Option<&str>,
    ) -> Result<(Message, Vec<Recipient>), Error> {
        let (ns, id, viewer) = (ns.to_string(), id.to_string(), viewer.map(str::to_string));
        self.with(move |db| {
            let not_found = || Error::NotFound(format!("no message {id:?} in this namespace"));
            let message = message_where(db, &ns, "id", &id)?.ok_or_else(not_found)?;
            if let Some(viewer) = &viewer {
                let involved = db
                    .query_one(
                        "SELECT ?3 = (SELECT sender FROM messages WHERE namespace = ?1 AND id = ?2)
                             OR EXISTS (SELECT 1 FROM deliveries d JOIN messages m ON m.seq = d.message_seq
                                        WHERE m.namespace = ?1 AND m.id = ?2 AND d.address = ?3)
                             OR EXISTS (SELECT 1 FROM messages m JOIN room_members rm
                                          ON rm.namespace = m.namespace AND rm.room = m.room
                                        WHERE m.namespace = ?1 AND m.id = ?2 AND rm.address = ?3)",
                        params![ns, id, viewer],
                    )?
                    .bool(0)?;
                if !involved {
                    return Err(not_found());
                }
            }
            let recipients = db
                .query(
                    "SELECT d.address, d.state, d.delivered_at, d.read_at, d.acknowledged_at
                     FROM deliveries d JOIN messages m ON m.seq = d.message_seq
                     WHERE m.namespace = ?1 AND m.id = ?2 ORDER BY d.address",
                    params![ns, id],
                )?
                .iter()
                .map(|r| {
                    Ok(Recipient {
                        address: r.text(0)?,
                        state: state(&r.text(1)?),
                        delivered_at: r.text(2)?,
                        read_at: r.opt_text(3)?,
                        acknowledged_at: r.opt_text(4)?,
                    })
                })
                .collect::<Result<Vec<_>, Error>>()?;
            Ok((message, recipients))
        })
        .await
    }

    /// Returns an address's `delivered` mail, oldest first, and marks it
    /// `read`, in one transaction.
    pub async fn fetch(&self, ns: &str, address: &str, limit: i64) -> Result<Vec<Delivery>, Error> {
        let (ns, address) = (ns.to_string(), address.to_string());
        self.with(move |db| {
            db.transaction(|db| {
                known_address(db, &ns, &address)?;
                let mut mail = inbox(db, &ns, &address, &[State::Delivered], limit)?;
                let read_at = now();
                for d in &mut mail {
                    db.execute(
                        "UPDATE deliveries SET state = 'read', read_at = ?4
                         WHERE namespace = ?1 AND address = ?2
                           AND message_seq = (SELECT seq FROM messages WHERE id = ?3)",
                        params![ns, address, d.message.id, read_at],
                    )?;
                    d.state = State::Read;
                    d.read_at = Some(read_at.clone());
                }
                Ok(mail)
            })
        })
        .await
    }

    /// Lists an address's mail in the given states, oldest first, changing
    /// nothing.
    pub async fn inbox(
        &self,
        ns: &str,
        address: &str,
        states: Vec<State>,
        limit: i64,
    ) -> Result<Vec<Delivery>, Error> {
        let (ns, address) = (ns.to_string(), address.to_string());
        self.with(move |db| {
            known_address(db, &ns, &address)?;
            inbox(db, &ns, &address, &states, limit)
        })
        .await
    }

    /// Acknowledges deliveries in an address's inbox. Ids already
    /// acknowledged, or not in this inbox, are skipped. Returns how many
    /// changed.
    pub async fn ack(&self, ns: &str, address: &str, ids: Vec<String>) -> Result<u64, Error> {
        let (ns, address) = (ns.to_string(), address.to_string());
        self.with(move |db| {
            db.transaction(|db| {
                known_address(db, &ns, &address)?;
                let at = now();
                let mut changed = 0;
                for id in &ids {
                    changed += db.execute(
                        "UPDATE deliveries SET state = 'acknowledged', acknowledged_at = ?4,
                             read_at = coalesce(read_at, ?4)
                         WHERE namespace = ?1 AND address = ?2 AND state <> 'acknowledged'
                           AND message_seq = (SELECT seq FROM messages WHERE namespace = ?1 AND id = ?3)",
                        params![ns, address, id, at],
                    )?;
                }
                Ok(changed)
            })
        })
        .await
    }

    /// A thread's messages, in the order they were accepted, or `not_found`
    /// if no message in this namespace is in it. With a `viewer`, only the
    /// messages that address sent or received.
    pub async fn thread(
        &self,
        ns: &str,
        thread: &str,
        limit: i64,
        viewer: Option<&str>,
    ) -> Result<Vec<Message>, Error> {
        let (ns, thread, viewer) = (
            ns.to_string(),
            thread.to_string(),
            viewer.map(str::to_string),
        );
        self.with(move |db| {
            let sql = format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages m
                 WHERE m.namespace = ?1 AND m.thread = ?2
                   AND (CAST(?4 AS TEXT) IS NULL OR m.sender = ?4 OR EXISTS (
                        SELECT 1 FROM deliveries d WHERE d.message_seq = m.seq AND d.address = ?4)
                     OR EXISTS (SELECT 1 FROM room_members rm
                        WHERE rm.namespace = m.namespace AND rm.room = m.room AND rm.address = ?4))
                 ORDER BY m.seq LIMIT ?3"
            );
            let messages = db
                .query(&sql, params![ns, thread, limit, viewer])?
                .iter()
                .map(|r| message(r, 0))
                .collect::<Result<Vec<_>, Error>>()?;
            if messages.is_empty() {
                return Err(Error::NotFound(format!(
                    "no thread {thread:?} in this namespace"
                )));
            }
            Ok(messages)
        })
        .await
    }
}

/// The send itself, inside the caller's transaction: committed by `send`,
/// rolled back by `try_send`.
fn send(db: &mut Db, ns: &str, m: NewMessage) -> Result<Sent, Error> {
    if let Some(first) = message_where(db, ns, "dedup_key", &m.dedup_key)? {
        return Ok((first, true, Vec::new()));
    }
    known_address(db, ns, &m.sender).map_err(|_| {
        Error::UnknownSender(format!("no address {:?} in this namespace", m.sender))
    })?;
    // The recipient is an address, or a channel: then one delivery to each
    // member at this moment, except the sender.
    let to_channel = is_channel(db, ns, &m.recipient)?;
    let recipients = if to_channel {
        let mut list = members(db, ns, &m.recipient)?;
        list.retain(|a| *a != m.sender);
        list
    } else if known_address(db, ns, &m.recipient).is_ok() {
        vec![m.recipient.clone()]
    } else {
        return Err(Error::UnknownRecipient(format!(
            "no address or channel {:?} in this namespace",
            m.recipient
        )));
    };
    let target = Target {
        to_channel,
        room: None,
        mentions: Vec::new(),
        recipients,
    };
    accept(db, ns, m, target)
}

/// Where a message goes, once its recipient is known: an address, a
/// channel's members, or a room's tagged members (RFC 0008).
pub(super) struct Target {
    pub to_channel: bool,
    pub room: Option<String>,
    pub mentions: Vec<String>,
    /// The addresses that get a delivery, and a wake.
    pub recipients: Vec<String>,
}

/// Accepts a message whose sender and target are checked: its thread and
/// hops, the limits, then the message and its deliveries, in the caller's
/// transaction. A send and a room post both end here.
pub(super) fn accept(db: &mut Db, ns: &str, m: NewMessage, target: Target) -> Result<Sent, Error> {
    let Target {
        to_channel,
        room,
        mentions,
        recipients,
    } = target;
    // A reply joins its original's thread unless it names one. A thread is
    // one chain (RFC 0003): a message is one hop further than what it
    // replies to, and than anything already in its thread, so a fresh
    // message cannot reset the count.
    let (thread, reply_hops) = match &m.in_reply_to {
        Some(id) => {
            let original = message_where(db, ns, "id", id)?.ok_or_else(|| {
                Error::UnknownReply(format!("no message {id:?} in this namespace"))
            })?;
            (
                m.thread.clone().unwrap_or(original.thread),
                Some(original.hops),
            )
        }
        None => (m.thread.clone().unwrap_or_else(|| new_id("th_")), None),
    };
    let thread_hops = thread_hops(db, ns, &thread)?;
    let hops = [reply_hops, thread_hops]
        .into_iter()
        .flatten()
        .map(|h| h + 1)
        .max()
        .unwrap_or(0);
    let limits = limits::load(db, ns)?;
    if hops > limits.hop_limit {
        return Err(Error::HopLimit(format!(
            "this message would be hop {hops}, over the limit of {}",
            limits.hop_limit
        )));
    }
    check_rates(db, ns, &limits, &m.sender, &m.recipient, &thread)?;
    if let Some(room) = &room {
        check_room_rate(db, ns, &limits, room)?;
    }
    let message = Message {
        id: new_id("msg_"),
        sender: m.sender,
        recipient: m.recipient,
        thread,
        kind: m.kind,
        body: m.body,
        in_reply_to: m.in_reply_to,
        labels: m.labels,
        hops,
        to_channel,
        accepted_at: now(),
        room,
        mentions: (!mentions.is_empty()).then_some(mentions),
    };
    let labels = message
        .labels
        .as_ref()
        .map(|l| Value::Object(l.clone()).to_string());
    let mentions = message
        .mentions
        .as_ref()
        .map(|m| serde_json::json!(m).to_string());
    // Another process may have taken the key since the check above (RFC
    // 0006): then nothing is inserted, and the first message is returned.
    let inserted = db.query_opt(
        "INSERT INTO messages (id, namespace, sender, recipient, thread, kind, body,
             in_reply_to, labels, hops, dedup_key, accepted_at, to_channel, room, mentions)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
         ON CONFLICT (namespace, dedup_key) DO NOTHING
         RETURNING seq",
        params![
            message.id.as_str(),
            ns,
            message.sender.as_str(),
            message.recipient.as_str(),
            message.thread.as_str(),
            message.kind.as_str(),
            message.body.as_str(),
            message.in_reply_to.as_deref(),
            labels,
            message.hops,
            m.dedup_key.as_str(),
            message.accepted_at.as_str(),
            message.to_channel,
            message.room.as_deref(),
            mentions
        ],
    )?;
    let Some(row) = inserted else {
        let first = message_where(db, ns, "dedup_key", &m.dedup_key)?.ok_or_else(|| {
            Error::Store("a deduplication key in use, but no message has it".into())
        })?;
        return Ok((first, true, Vec::new()));
    };
    let seq = row.int(0)?;
    for address in &recipients {
        db.execute(
            "INSERT INTO deliveries (message_seq, namespace, address, state, delivered_at)
             VALUES (?1, ?2, ?3, 'delivered', ?4)",
            params![seq, ns, address, message.accepted_at.as_str()],
        )?;
        join_wake(db, ns, address, limits.wake_window_ms)?;
    }
    Ok((message, false, recipients))
}

pub(super) const MESSAGE_COLUMNS: &str = "m.id, m.sender, m.recipient, m.thread, m.kind, m.body, m.in_reply_to, m.labels, m.hops, m.accepted_at, m.to_channel, m.room, m.mentions";

/// One message found by a column (`id` or `dedup_key`) in a namespace.
pub(super) fn message_where(
    db: &mut Db,
    ns: &str,
    column: &str,
    value: &str,
) -> Result<Option<Message>, Error> {
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages m WHERE m.namespace = ?1 AND m.{column} = ?2"
    );
    db.query_opt(&sql, params![ns, value])?
        .map(|r| message(&r, 0))
        .transpose()
}

fn inbox(
    db: &mut Db,
    ns: &str,
    address: &str,
    states: &[State],
    limit: i64,
) -> Result<Vec<Delivery>, Error> {
    // The states are three fixed words, so they can go into the SQL as
    // literals; everything the caller sends goes in as a parameter.
    let list = states
        .iter()
        .map(|s| format!("'{}'", s.as_str()))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS}, d.state, d.delivered_at, d.read_at, d.acknowledged_at
         FROM deliveries d JOIN messages m ON m.seq = d.message_seq
         WHERE d.namespace = ?1 AND d.address = ?2 AND d.state IN ({list})
         ORDER BY d.message_seq LIMIT ?3"
    );
    db.query(&sql, params![ns, address, limit])?
        .iter()
        .map(|r| {
            Ok(Delivery {
                message: message(r, 0)?,
                state: state(&r.text(13)?),
                delivered_at: r.text(14)?,
                read_at: r.opt_text(15)?,
                acknowledged_at: r.opt_text(16)?,
            })
        })
        .collect()
}

/// A message from a row whose columns start at `at`, in MESSAGE_COLUMNS order.
pub(super) fn message(r: &Row, at: usize) -> Result<Message, Error> {
    Ok(Message {
        id: r.text(at)?,
        sender: r.text(at + 1)?,
        recipient: r.text(at + 2)?,
        thread: r.text(at + 3)?,
        kind: r.text(at + 4)?,
        body: r.text(at + 5)?,
        in_reply_to: r.opt_text(at + 6)?,
        labels: r
            .opt_text(at + 7)?
            .and_then(|l| serde_json::from_str::<Map<String, Value>>(&l).ok()),
        hops: r.int(at + 8)?,
        accepted_at: r.text(at + 9)?,
        to_channel: r.bool(at + 10)?,
        room: r.opt_text(at + 11)?,
        mentions: r
            .opt_text(at + 12)?
            .and_then(|m| serde_json::from_str::<Vec<String>>(&m).ok()),
    })
}

fn state(s: &str) -> State {
    // The column's CHECK allows only the three states.
    State::parse(s).unwrap_or(State::Delivered)
}
