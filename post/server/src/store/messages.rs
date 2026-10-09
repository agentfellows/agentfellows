//! Messages: send, read, acknowledge (RFC 0001).

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Map, Value};

use super::Store;
use super::addresses::known_address;
use crate::Error;
use crate::model::{Delivery, Message, NewMessage, Recipient, State, new_id, now};

impl Store {
    /// Sends a message (RFC 0001): stored with its delivery in one
    /// transaction, or, if the deduplication key was used, the first message
    /// returned and nothing stored. Returns the message and whether it was a
    /// duplicate.
    pub async fn send(&self, ns: &str, m: NewMessage) -> Result<(Message, bool), Error> {
        m.validate()?;
        let ns = ns.to_string();
        self.with(move |c| {
            // IMMEDIATE takes the write lock at the start, so the checks below
            // and the insert see the same database.
            let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
            if let Some(first) = message_where(&tx, &ns, "dedup_key", &m.dedup_key)? {
                return Ok((first, true));
            }
            for (who, error) in [(&m.sender, "sender"), (&m.recipient, "recipient")] {
                let exists: bool = tx.query_row(
                    "SELECT EXISTS (SELECT 1 FROM addresses WHERE namespace = ?1 AND address = ?2)",
                    params![ns, who],
                    |r| r.get(0),
                )?;
                if !exists {
                    let text = format!("no address {who:?} in this namespace");
                    return Err(if error == "sender" {
                        Error::UnknownSender(text)
                    } else {
                        Error::UnknownRecipient(text)
                    });
                }
            }
            // A reply joins its original's thread unless it names one, and is
            // one hop further along the chain.
            let (thread, hops) = match &m.in_reply_to {
                Some(id) => {
                    let original = message_where(&tx, &ns, "id", id)?.ok_or_else(|| {
                        Error::UnknownReply(format!("no message {id:?} in this namespace"))
                    })?;
                    (
                        m.thread.clone().unwrap_or(original.thread),
                        original.hops + 1,
                    )
                }
                None => (m.thread.clone().unwrap_or_else(|| new_id("th_")), 0),
            };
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
                accepted_at: now(),
            };
            let labels = message
                .labels
                .as_ref()
                .map(|l| Value::Object(l.clone()).to_string());
            tx.execute(
                "INSERT INTO messages (id, namespace, sender, recipient, thread, kind, body,
                     in_reply_to, labels, hops, dedup_key, accepted_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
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
                    message.accepted_at
                ],
            )?;
            let seq = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO deliveries (message_seq, namespace, address, state, delivered_at)
                 VALUES (?1, ?2, ?3, 'delivered', ?4)",
                params![seq, ns, message.recipient, message.accepted_at],
            )?;
            tx.commit()?;
            Ok((message, false))
        })
        .await
    }

    /// One message, with every delivery of it.
    pub async fn message(&self, ns: &str, id: &str) -> Result<(Message, Vec<Recipient>), Error> {
        let (ns, id) = (ns.to_string(), id.to_string());
        self.with(move |c| {
            let message = message_where(c, &ns, "id", &id)?
                .ok_or_else(|| Error::NotFound(format!("no message {id:?} in this namespace")))?;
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
}

const MESSAGE_COLUMNS: &str = "m.id, m.sender, m.recipient, m.thread, m.kind, m.body, m.in_reply_to, m.labels, m.hops, m.accepted_at";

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
            state: state(r.get::<_, String>(10)?),
            delivered_at: r.get(11)?,
            read_at: r.get(12)?,
            acknowledged_at: r.get(13)?,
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
    })
}

fn state(s: String) -> State {
    // The column's CHECK allows only the three states.
    State::parse(&s).unwrap_or(State::Delivered)
}
