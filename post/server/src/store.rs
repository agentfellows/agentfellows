//! Durable state (ADR 0005). Every query is scoped to one namespace.
//!
//! M1 has the SQLite store only. SQLite's API blocks, so each call runs on
//! tokio's blocking threads (`spawn_blocking`), one at a time through a
//! mutex: SQLite has one writer anyway, and this keeps every send a single
//! serial transaction.

use std::path::Path;
use std::sync::{Arc, Mutex};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::Error;
use crate::model::{AddressInfo, Delivery, Message, NewMessage, Recipient, State, new_id, now};

/// The namespace `init` creates.
pub const DEFAULT_NAMESPACE: &str = "default";

/// The schema's changes, in order. Version n is `MIGRATIONS[n - 1]`.
const MIGRATIONS: &[&str] = &[V1];

/// Version 1: namespaces, keys, addresses, messages, deliveries (RFC 0001, M1).
const V1: &str = "
CREATE TABLE namespaces (
    id         TEXT PRIMARY KEY,
    created_at TEXT NOT NULL
);
CREATE TABLE api_keys (
    hash       TEXT PRIMARY KEY,              -- SHA-256 of the key, in hex
    namespace  TEXT NOT NULL REFERENCES namespaces (id),
    name       TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked_at TEXT
);
CREATE TABLE addresses (
    namespace  TEXT NOT NULL REFERENCES namespaces (id),
    address    TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (namespace, address)
);
-- seq is the order messages were accepted in; id is what callers see.
CREATE TABLE messages (
    seq         INTEGER PRIMARY KEY AUTOINCREMENT,
    id          TEXT NOT NULL UNIQUE,
    namespace   TEXT NOT NULL REFERENCES namespaces (id),
    sender      TEXT NOT NULL,
    recipient   TEXT NOT NULL,
    thread      TEXT NOT NULL,
    kind        TEXT NOT NULL,
    body        TEXT NOT NULL,
    in_reply_to TEXT,
    labels      TEXT,                         -- JSON, returned as it came
    hops        INTEGER NOT NULL,
    dedup_key   TEXT NOT NULL,
    accepted_at TEXT NOT NULL,
    UNIQUE (namespace, dedup_key)
);
CREATE INDEX messages_thread ON messages (namespace, thread, seq);
CREATE TABLE deliveries (
    message_seq     INTEGER NOT NULL REFERENCES messages (seq),
    namespace       TEXT NOT NULL,
    address         TEXT NOT NULL,
    state           TEXT NOT NULL CHECK (state IN ('delivered', 'read', 'acknowledged')),
    delivered_at    TEXT NOT NULL,
    read_at         TEXT,
    acknowledged_at TEXT,
    PRIMARY KEY (namespace, address, message_seq),
    FOREIGN KEY (namespace, address) REFERENCES addresses (namespace, address)
);
CREATE INDEX deliveries_by_state ON deliveries (namespace, address, state, message_seq);
";

/// The store. Cloning is cheap: clones share one connection.
#[derive(Clone)]
pub struct Store {
    conn: Arc<Mutex<Connection>>,
}

impl Store {
    /// Opens (or creates) the database file and brings its schema up to date.
    pub fn open(path: &Path) -> Result<Store, Error> {
        let mut conn = Connection::open(path)?;
        // WAL lets reads proceed beside a write. synchronous = FULL makes a
        // commit wait for the disk, so a send that returned survives even the
        // machine losing power, not only the process dying.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&mut conn)?;
        Ok(Store {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Runs `f` with the connection on a blocking thread.
    async fn with<T, F>(&self, f: F) -> Result<T, Error>
    where
        T: Send + 'static,
        F: FnOnce(&mut Connection) -> Result<T, Error> + Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            // A panic while holding the lock poisons it; the connection is
            // still sound, so carry on with it.
            let mut conn = conn.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            f(&mut conn)
        })
        .await
        .map_err(|e| Error::Store(format!("store task: {e}")))?
    }

    /// Creates a namespace if it does not exist.
    pub async fn create_namespace(&self, namespace: &str) -> Result<(), Error> {
        let namespace = namespace.to_string();
        self.with(move |c| {
            c.execute(
                "INSERT INTO namespaces (id, created_at) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
                params![namespace, now()],
            )?;
            Ok(())
        })
        .await
    }

    /// Makes a key for a namespace and returns it. Only its hash is kept, so
    /// this is the one time it can be seen.
    pub async fn create_key(&self, namespace: &str, name: &str) -> Result<String, Error> {
        let key = new_key()?;
        let (namespace, name, hash) = (namespace.to_string(), name.to_string(), hash(&key));
        self.with(move |c| {
            c.execute(
                "INSERT INTO api_keys (hash, namespace, name, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![hash, namespace, name, now()],
            )?;
            Ok(())
        })
        .await?;
        Ok(key)
    }

    /// The namespace a key belongs to, if it is a valid key.
    pub async fn namespace_for(&self, key: &str) -> Result<Option<String>, Error> {
        let hash = hash(key);
        self.with(move |c| {
            Ok(c.query_row(
                "SELECT namespace FROM api_keys WHERE hash = ?1 AND revoked_at IS NULL",
                params![hash],
                |r| r.get(0),
            )
            .optional()?)
        })
        .await
    }

    /// Creates an address. Returns whether it was new.
    pub async fn put_address(&self, ns: &str, address: &str) -> Result<bool, Error> {
        crate::model::address(address)?;
        let (ns, address) = (ns.to_string(), address.to_string());
        self.with(move |c| {
            let n = c.execute(
                "INSERT INTO addresses (namespace, address, created_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO NOTHING",
                params![ns, address, now()],
            )?;
            Ok(n == 1)
        })
        .await
    }

    pub async fn addresses(&self, ns: &str) -> Result<Vec<AddressInfo>, Error> {
        let ns = ns.to_string();
        self.with(move |c| {
            let mut stmt = c.prepare(
                "SELECT a.address, a.created_at,
                     (SELECT count(*) FROM deliveries d
                      WHERE d.namespace = a.namespace AND d.address = a.address AND d.state = 'delivered'),
                     (SELECT count(*) FROM deliveries d
                      WHERE d.namespace = a.namespace AND d.address = a.address AND d.state <> 'acknowledged')
                 FROM addresses a WHERE a.namespace = ?1 ORDER BY a.address",
            )?;
            let rows = stmt.query_map(params![ns], |r| {
                Ok(AddressInfo {
                    address: r.get(0)?,
                    created_at: r.get(1)?,
                    unread: r.get(2)?,
                    unacknowledged: r.get(3)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
        })
        .await
    }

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

fn migrate(conn: &mut Connection) -> Result<(), Error> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS schema_version (
             version    INTEGER PRIMARY KEY,
             applied_at TEXT NOT NULL
         )",
    )?;
    let current: i64 = conn.query_row(
        "SELECT coalesce(max(version), 0) FROM schema_version",
        [],
        |r| r.get(0),
    )?;
    if current > MIGRATIONS.len() as i64 {
        return Err(Error::Store(format!(
            "the database is at schema version {current}, newer than this agent-post ({}); upgrade agent-post",
            MIGRATIONS.len()
        )));
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current as usize) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.execute(
            "INSERT INTO schema_version (version, applied_at) VALUES (?1, ?2)",
            params![i as i64 + 1, now()],
        )?;
        tx.commit()?;
    }
    Ok(())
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

fn known_address(c: &Connection, ns: &str, address: &str) -> Result<(), Error> {
    let exists: bool = c.query_row(
        "SELECT EXISTS (SELECT 1 FROM addresses WHERE namespace = ?1 AND address = ?2)",
        params![ns, address],
        |r| r.get(0),
    )?;
    if exists {
        Ok(())
    } else {
        Err(Error::NotFound(format!(
            "no address {address:?} in this namespace"
        )))
    }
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

/// A new key: `ap_` and 32 random bytes in hex.
fn new_key() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Store(format!("random: {e}")))?;
    Ok(format!("ap_{}", hex(&bytes)))
}

fn hash(key: &str) -> String {
    hex(&Sha256::digest(key.as_bytes()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
