//! The tables, and bringing a database up to date.

use rusqlite::{Connection, params};

use crate::Error;
use crate::model::now;

/// The schema's changes, in order. Version n is `MIGRATIONS[n - 1]`.
const MIGRATIONS: &[&str] = &[V1, V2];

/// Version 2: channels and their members (M2). A message to a channel is
/// marked, and has one delivery per member at the moment it was sent.
const V2: &str = "
CREATE TABLE channels (
    namespace  TEXT NOT NULL REFERENCES namespaces (id),
    name       TEXT NOT NULL,
    created_at TEXT NOT NULL,
    PRIMARY KEY (namespace, name)
);
CREATE TABLE channel_members (
    namespace TEXT NOT NULL,
    channel   TEXT NOT NULL,
    address   TEXT NOT NULL,
    added_at  TEXT NOT NULL,
    PRIMARY KEY (namespace, channel, address),
    FOREIGN KEY (namespace, channel) REFERENCES channels (namespace, name),
    FOREIGN KEY (namespace, address) REFERENCES addresses (namespace, address)
);
ALTER TABLE messages ADD COLUMN to_channel INTEGER NOT NULL DEFAULT 0;
";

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

pub(super) fn migrate(conn: &mut Connection) -> Result<(), Error> {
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
