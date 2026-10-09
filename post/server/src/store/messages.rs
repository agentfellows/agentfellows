//! Messages: send, read, acknowledge (RFC 0001).

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Map, Value};

use super::Store;
use super::addresses::known_address;
use super::channels::{is_channel, members};
use super::limits::{self, check_rates, thread_hops};
use super::wakes::join_wake;
use crate::Error;
use crate::model::{Delivery, Message, NewMessage, Recipient, State, new_id, now};

impl Store {
    /// Sends a message (RFC 0001): stored with its deliveries in one
    /// transaction, or, if the deduplication key was used, the first message
    /// returned and nothing stored. Returns the message and whether it was a
    /// duplicate.
    pub async fn send(&self, ns: &str, m: NewMessage) -> Result<(Message, bool), Error> {
        let (message, duplicate, _) = self.send_or_try(ns, m, true).await?;
        Ok((message, duplicate))
    }

    /// Runs every check a send makes, and stores nothing: what would be sent,
    /// to whom, or the first message if the key was used. The pre-delivery
    /// hook (RFC 0004) is asked about this, outside any transaction, before
    /// the real send checks again and stores it.
    pub async fn try_send(
        &self,
        ns: &str,
        m: NewMessage,
    ) -> Result<(Message, bool, Vec<String>), Error> {
        self.send_or_try(ns, m, false).await
    }

    /// A send, committed only if `store`; otherwise the transaction is rolled
    /// back when it is dropped, and the result only says what would happen.
    async fn send_or_try(
        &self,
        ns: &str,
        m: NewMessage,
        store: bool,
    ) -> Result<(Message, bool, Vec<String>), Error> {
        m.validate()?;
        let ns = ns.to_string();
        self.with(move |c| {
            // IMMEDIATE takes the write lock at the start, so the checks below
            // and the insert see the same database.
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(first) = message_where(&tx, &ns, "dedup_key", &m.dedup_key)? {
                return Ok((first, true, Vec::new()));
            }
            let sender_exists: bool = tx.query_row(
                "SELECT EXISTS (SELECT 1 FROM addresses WHERE namespace = ?1 AND address = ?2)",
                params![ns, m.sender],
                |r| r.get(0),
            )?;
            if !sender_exists {
                return Err(Error::UnknownSender(format!(
                    "no address {:?} in this namespace",
                    m.sender
                )));
            }
            // The recipient is an address, or a channel: then one delivery to
            // each member at this moment, except the sender.
            let to_channel = is_channel(&tx, &ns, &m.recipient)?;
            let recipients = if to_channel {
                let mut list = members(&tx, &ns, &m.recipient)?;
                list.retain(|a| *a != m.sender);
                list
            } else if known_address(&tx, &ns, &m.recipient).is_ok() {
                vec![m.recipient.clone()]
            } else {
                return Err(Error::UnknownRecipient(format!(
                    "no address or channel {:?} in this namespace",
                    m.recipient
                )));
            };
            // A reply joins its original's thread unless it names one. A
            // thread is one chain (RFC 0003): a message is one hop further
            // than what it replies to, and than anything already in its
            // thread, so a fresh message cannot reset the count.
            let (thread, reply_hops) = match &m.in_reply_to {
                Some(id) => {
                    let original = message_where(&tx, &ns, "id", id)?.ok_or_else(|| {
                        Error::UnknownReply(format!("no message {id:?} in this namespace"))
                    })?;
                    (
                        m.thread.clone().unwrap_or(original.thread),
                        Some(original.hops),
                    )
                }
                None => (m.thread.clone().unwrap_or_else(|| new_id("th_")), None),
            };
            let thread_hops = thread_hops(&tx, &ns, &thread)?;
            let hops = [reply_hops, thread_hops]
                .into_iter()
                .flatten()
                .map(|h| h + 1)
                .max()
                .unwrap_or(0);
            let limits = limits::load(&tx, &ns)?;
            if hops > limits.hop_limit {
                return Err(Error::HopLimit(format!(
                    "this message would be hop {hops}, over the limit of {}",
                    limits.hop_limit
                )));
            }
            check_rates(&tx, &ns, &limits, &m.sender, &m.recipient, &thread)?;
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
            };
            let labels = message
                .labels
                .as_ref()
                .map(|l| Value::Object(l.clone()).to_string());
            tx.execute(
                "INSERT INTO messages (id, namespace, sender, recipient, thread, kind, body,
                     in_reply_to, labels, hops, dedup_key, accepted_at, to_channel)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                params![
                    message.id,
                    ns,
                    message.sender,
                    message.recipient,
                    message.thread,
                    message.kind,
                    message.body,
                    message.in_reply_to,
                    labels,
                    message.hops,
                    m.dedup_key,
                    message.accepted_at,
                    message.to_channel
                ],
            )?;
            let seq = tx.last_insert_rowid();
            for address in &recipients {
                tx.execute(
                    "INSERT INTO deliveries (message_seq, namespace, address, state, delivered_at)
                     VALUES (?1, ?2, ?3, 'delivered', ?4)",
                    params![seq, ns, address, message.accepted_at],
                )?;
                join_wake(&tx, &ns, address, limits.wake_window_ms)?;
            }
            if store {
                tx.commit()?;
            }
            Ok((message, false, recipients))
        })
        .await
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
        self.with(move |c| {
            let not_found = || Error::NotFound(format!("no message {id:?} in this namespace"));
            let message = message_where(c, &ns, "id", &id)?.ok_or_else(not_found)?;
            if let Some(viewer) = &viewer {
                let involved: bool = c.query_row(
                    "SELECT ?3 = (SELECT sender FROM messages WHERE namespace = ?1 AND id = ?2)
                         OR EXISTS (SELECT 1 FROM deliveries d JOIN messages m ON m.seq = d.message_seq
                                    WHERE m.namespace = ?1 AND m.id = ?2 AND d.address = ?3)",
                    params![ns, id, viewer],
                    |r| r.get(0),
                )?;
                if !involved {
                    return Err(not_found());
                }
            }
            let mut stmt = c.prepare(
                "SELECT d.address, d.state, d.delivered_at, d.read_at, d.acknowledged_at
                 FROM deliveries d JOIN messages m ON m.seq = d.message_seq
                 WHERE m.namespace = ?1 AND m.id = ?2 ORDER BY d.address",
            )?;
            let rows = stmt.query_map(params![ns, id], |r| {
                Ok(Recipient {
                    address: r.get(0)?,
                    state: state(r.get::<_, String>(1)?),
                    delivered_at: r.get(2)?,
                    read_at: r.get(3)?,
                    acknowledged_at: r.get(4)?,
                })
            })?;
            Ok((message, rows.collect::<Result<Vec<_>, _>>()?))
        })
        .await
    }

    /// Returns an address's `delivered` mail, oldest first, and marks it
    /// `read`, in one transaction.
    pub async fn fetch(&self, ns: &str, address: &str, limit: i64) -> Result<Vec<Delivery>, Error> {
        let (ns, address) = (ns.to_string(), address.to_string());
        self.with(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            known_address(&tx, &ns, &address)?;
            let mut mail = inbox(&tx, &ns, &address, &[State::Delivered], limit)?;
            let read_at = now();
            for d in &mut mail {
                tx.execute(
                    "UPDATE deliveries SET state = 'read', read_at = ?4
                     WHERE namespace = ?1 AND address = ?2
                       AND message_seq = (SELECT seq FROM messages WHERE id = ?3)",
                    params![ns, address, d.message.id, read_at],
                )?;
                d.state = State::Read;
                d.read_at = Some(read_at.clone());
            }
            tx.commit()?;
            Ok(mail)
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
        self.with(move |c| {
            known_address(c, &ns, &address)?;
            inbox(c, &ns, &address, &states, limit)
        })
        .await
    }

    /// Acknowledges deliveries in an address's inbox. Ids already
    /// acknowledged, or not in this inbox, are skipped. Returns how many
    /// changed.
    pub async fn ack(&self, ns: &str, address: &str, ids: Vec<String>) -> Result<usize, Error> {
        let (ns, address) = (ns.to_string(), address.to_string());
        self.with(move |c| {
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            known_address(&tx, &ns, &address)?;
            let at = now();
            let mut changed = 0;
            for id in &ids {
                changed += tx.execute(
                    "UPDATE deliveries SET state = 'acknowledged', acknowledged_at = ?4,
                         read_at = coalesce(read_at, ?4)
                     WHERE namespace = ?1 AND address = ?2 AND state <> 'acknowledged'
                       AND message_seq = (SELECT seq FROM messages WHERE namespace = ?1 AND id = ?3)",
                    params![ns, address, id, at],
                )?;
            }
            tx.commit()?;
            Ok(changed)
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
        self.with(move |c| {
            let sql = format!(
                "SELECT {MESSAGE_COLUMNS} FROM messages m
                 WHERE m.namespace = ?1 AND m.thread = ?2
                   AND (?4 IS NULL OR m.sender = ?4 OR EXISTS (
                        SELECT 1 FROM deliveries d WHERE d.message_seq = m.seq AND d.address = ?4))
                 ORDER BY m.seq LIMIT ?3"
            );
            let messages: Vec<Message> = c
                .prepare(&sql)?
                .query_map(params![ns, thread, limit, viewer], |r| message(r, 0))?
                .collect::<Result<_, _>>()?;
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

const MESSAGE_COLUMNS: &str = "m.id, m.sender, m.recipient, m.thread, m.kind, m.body, m.in_reply_to, m.labels, m.hops, m.accepted_at, m.to_channel";

/// One message found by a column (`id` or `dedup_key`) in a namespace.
fn message_where(
    c: &Connection,
    ns: &str,
    column: &str,
    value: &str,
) -> Result<Option<Message>, Error> {
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS} FROM messages m WHERE m.namespace = ?1 AND m.{column} = ?2"
    );
    Ok(c.query_row(&sql, params![ns, value], |r| message(r, 0))
        .optional()?)
}

fn inbox(
    c: &Connection,
    ns: &str,
    address: &str,
    states: &[State],
    limit: i64,
) -> Result<Vec<Delivery>, Error> {
    let states: Vec<&str> = states.iter().map(|s| s.as_str()).collect();
    // The states are three fixed words, so they can go into the SQL as
    // literals; everything the caller sends goes in as a parameter.
    let list = states
        .iter()
        .map(|s| format!("'{s}'"))
        .collect::<Vec<_>>()
        .join(", ");
    let sql = format!(
        "SELECT {MESSAGE_COLUMNS}, d.state, d.delivered_at, d.read_at, d.acknowledged_at
         FROM deliveries d JOIN messages m ON m.seq = d.message_seq
         WHERE d.namespace = ?1 AND d.address = ?2 AND d.state IN ({list})
         ORDER BY d.message_seq LIMIT ?3"
    );
    let mut stmt = c.prepare(&sql)?;
    let rows = stmt.query_map(params![ns, address, limit], |r| {
        Ok(Delivery {
            message: message(r, 0)?,
            state: state(r.get::<_, String>(11)?),
            delivered_at: r.get(12)?,
            read_at: r.get(13)?,
            acknowledged_at: r.get(14)?,
        })
    })?;
    Ok(rows.collect::<Result<Vec<_>, _>>()?)
}

/// A message from a row whose columns start at `at`, in MESSAGE_COLUMNS order.
fn message(r: &rusqlite::Row, at: usize) -> rusqlite::Result<Message> {
    let labels: Option<String> = r.get(at + 7)?;
    Ok(Message {
        id: r.get(at)?,
        sender: r.get(at + 1)?,
        recipient: r.get(at + 2)?,
        thread: r.get(at + 3)?,
        kind: r.get(at + 4)?,
        body: r.get(at + 5)?,
        in_reply_to: r.get(at + 6)?,
        labels: labels.and_then(|l| serde_json::from_str::<Map<String, Value>>(&l).ok()),
        hops: r.get(at + 8)?,
        accepted_at: r.get(at + 9)?,
        to_channel: r.get(at + 10)?,
    })
}

fn state(s: String) -> State {
    // The column's CHECK allows only the three states.
    State::parse(&s).unwrap_or(State::Delivered)
}
