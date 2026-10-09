//! The tables, and bringing a database up to date.

use super::db::{Db, params};
use crate::Error;
use crate::model::now;

/// SQLite's schema changes, in order. Version n is `SQLITE[n - 1]`. Each
/// has a twin in `POSTGRES` with the same tables (RFC 0006).
const SQLITE: &[&str] = &[V1, V2, V3, V4, V5];

/// Postgres's schema changes, version for version with SQLite's. Whole
/// numbers are BIGINT, read as i64 like SQLite's INTEGER; identities are
/// generated; times are text in both.
const POSTGRES: &[&str] = &[P1, P2, P3, P4, P5];

/// Version 5: rooms, their members and read marks, posts as messages, and
/// two more limits (RFC 0008, M6).
const V5: &str = "
CREATE TABLE rooms (
    namespace  TEXT NOT NULL REFERENCES namespaces (id),
    name       TEXT NOT NULL,
    topic      TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    PRIMARY KEY (namespace, name)
);
CREATE TABLE room_members (
    namespace TEXT NOT NULL,
    room      TEXT NOT NULL,
    address   TEXT NOT NULL,
    joined_at TEXT NOT NULL,
    PRIMARY KEY (namespace, room, address),
    FOREIGN KEY (namespace, room) REFERENCES rooms (namespace, name),
    FOREIGN KEY (namespace, address) REFERENCES addresses (namespace, address)
);
-- How far each member has read a room: the seq of the last post it read.
CREATE TABLE room_reads (
    namespace TEXT NOT NULL,
    room      TEXT NOT NULL,
    address   TEXT NOT NULL,
    last_seq  INTEGER NOT NULL,
    PRIMARY KEY (namespace, room, address)
);
-- A post is a message whose recipient is the room; mentions is a JSON list.
ALTER TABLE messages ADD COLUMN room TEXT;
ALTER TABLE messages ADD COLUMN mentions TEXT;
CREATE INDEX messages_room ON messages (namespace, room, seq) WHERE room IS NOT NULL;
ALTER TABLE limits ADD COLUMN room_per_minute INTEGER NOT NULL DEFAULT 60;
ALTER TABLE limits ADD COLUMN mentions_per_post INTEGER NOT NULL DEFAULT 5;
";

const P5: &str = "
CREATE TABLE rooms (
    namespace  TEXT NOT NULL REFERENCES namespaces (id),
    name       TEXT NOT NULL,
    topic      TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL,
    PRIMARY KEY (namespace, name)
);
CREATE TABLE room_members (
    namespace TEXT NOT NULL,
    room      TEXT NOT NULL,
    address   TEXT NOT NULL,
    joined_at TEXT NOT NULL,
    PRIMARY KEY (namespace, room, address),
    FOREIGN KEY (namespace, room) REFERENCES rooms (namespace, name),
    FOREIGN KEY (namespace, address) REFERENCES addresses (namespace, address)
);
-- How far each member has read a room: the seq of the last post it read.
CREATE TABLE room_reads (
    namespace TEXT NOT NULL,
    room      TEXT NOT NULL,
    address   TEXT NOT NULL,
    last_seq  BIGINT NOT NULL,
    PRIMARY KEY (namespace, room, address)
);
-- A post is a message whose recipient is the room; mentions is a JSON list.
ALTER TABLE messages ADD COLUMN room TEXT;
ALTER TABLE messages ADD COLUMN mentions TEXT;
CREATE INDEX messages_room ON messages (namespace, room, seq) WHERE room IS NOT NULL;
ALTER TABLE limits ADD COLUMN room_per_minute BIGINT NOT NULL DEFAULT 60;
ALTER TABLE limits ADD COLUMN mentions_per_post BIGINT NOT NULL DEFAULT 5;
";

const P1: &str = "
CREATE TABLE namespaces (
    id         TEXT PRIMARY KEY,
    created_at TEXT NOT NULL
);
CREATE TABLE api_keys (
    hash       TEXT PRIMARY KEY,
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
CREATE TABLE messages (
    seq         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    id          TEXT NOT NULL UNIQUE,
    namespace   TEXT NOT NULL REFERENCES namespaces (id),
    sender      TEXT NOT NULL,
    recipient   TEXT NOT NULL,
    thread      TEXT NOT NULL,
    kind        TEXT NOT NULL,
    body        TEXT NOT NULL,
    in_reply_to TEXT,
    labels      TEXT,
    hops        BIGINT NOT NULL,
    dedup_key   TEXT NOT NULL,
    accepted_at TEXT NOT NULL,
    UNIQUE (namespace, dedup_key)
);
CREATE INDEX messages_thread ON messages (namespace, thread, seq);
CREATE TABLE deliveries (
    message_seq     BIGINT NOT NULL REFERENCES messages (seq),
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

const P2: &str = "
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
ALTER TABLE messages ADD COLUMN to_channel BIGINT NOT NULL DEFAULT 0;
";

const P3: &str = "
CREATE TABLE limits (
    namespace         TEXT PRIMARY KEY REFERENCES namespaces (id),
    hop_limit         BIGINT NOT NULL,
    sender_per_minute BIGINT NOT NULL,
    pair_per_minute   BIGINT NOT NULL,
    thread_per_minute BIGINT NOT NULL,
    wake_window_ms    BIGINT NOT NULL
);
CREATE TABLE wakes (
    id         BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    namespace  TEXT NOT NULL REFERENCES namespaces (id),
    address    TEXT NOT NULL,
    opened_at  TEXT NOT NULL,
    due_at     TEXT NOT NULL,
    deliveries BIGINT NOT NULL,
    emitted_at TEXT
);
CREATE UNIQUE INDEX wakes_open ON wakes (namespace, address) WHERE emitted_at IS NULL;
CREATE INDEX wakes_due ON wakes (due_at) WHERE emitted_at IS NULL;
CREATE INDEX messages_sender ON messages (namespace, sender, accepted_at);
CREATE INDEX messages_pair ON messages (namespace, sender, recipient, accepted_at);
CREATE INDEX messages_thread_time ON messages (namespace, thread, accepted_at);
";

const P4: &str = "
ALTER TABLE api_keys ADD COLUMN address TEXT;
CREATE TABLE hooks (
    namespace      TEXT PRIMARY KEY REFERENCES namespaces (id),
    hook_url       TEXT,
    wake_url       TEXT,
    signing_secret TEXT NOT NULL
);
ALTER TABLE wakes ADD COLUMN next_attempt_at TEXT;
ALTER TABLE wakes ADD COLUMN attempts BIGINT NOT NULL DEFAULT 0;
ALTER TABLE wakes ADD COLUMN sent_at TEXT;
ALTER TABLE wakes ADD COLUMN given_up_at TEXT;
CREATE INDEX wakes_to_send ON wakes (next_attempt_at) WHERE sent_at IS NULL AND given_up_at IS NULL;
";

/// Version 4: keys for one address, the hook and wake URLs, and sending
/// wakes to the application (RFC 0004, M4).
const V4: &str = "
ALTER TABLE api_keys ADD COLUMN address TEXT;
CREATE TABLE hooks (
    namespace      TEXT PRIMARY KEY REFERENCES namespaces (id),
    hook_url       TEXT,
    wake_url       TEXT,
    signing_secret TEXT NOT NULL
);
-- A wake to post to the namespace's wake_url: when to try next, how many
-- tries so far, and when it was delivered or given up.
ALTER TABLE wakes ADD COLUMN next_attempt_at TEXT;
ALTER TABLE wakes ADD COLUMN attempts INTEGER NOT NULL DEFAULT 0;
ALTER TABLE wakes ADD COLUMN sent_at TEXT;
ALTER TABLE wakes ADD COLUMN given_up_at TEXT;
CREATE INDEX wakes_to_send ON wakes (next_attempt_at) WHERE sent_at IS NULL AND given_up_at IS NULL;
";

/// Version 3: limits and wakes (RFC 0003, M3). A namespace without a row in
/// `limits` has the defaults. One open wake per address at a time.
const V3: &str = "
CREATE TABLE limits (
    namespace         TEXT PRIMARY KEY REFERENCES namespaces (id),
    hop_limit         INTEGER NOT NULL,
    sender_per_minute INTEGER NOT NULL,
    pair_per_minute   INTEGER NOT NULL,
    thread_per_minute INTEGER NOT NULL,
    wake_window_ms    INTEGER NOT NULL
);
CREATE TABLE wakes (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    namespace  TEXT NOT NULL REFERENCES namespaces (id),
    address    TEXT NOT NULL,
    opened_at  TEXT NOT NULL,
    due_at     TEXT NOT NULL,
    deliveries INTEGER NOT NULL,
    emitted_at TEXT
);
CREATE UNIQUE INDEX wakes_open ON wakes (namespace, address) WHERE emitted_at IS NULL;
CREATE INDEX wakes_due ON wakes (due_at) WHERE emitted_at IS NULL;
CREATE INDEX messages_sender ON messages (namespace, sender, accepted_at);
CREATE INDEX messages_pair ON messages (namespace, sender, recipient, accepted_at);
CREATE INDEX messages_thread_time ON messages (namespace, thread, accepted_at);
";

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

/// Brings the schema up to date: only the versions it lacks, each in a
/// transaction. On Postgres an advisory lock keeps two processes starting
/// together from both migrating.
pub(super) fn migrate(db: &mut Db) -> Result<(), Error> {
    let postgres = db.is_postgres();
    if postgres {
        db.batch("SELECT pg_advisory_lock(hashtext('agent-post migrate'))")?;
    }
    let result = apply(db, if postgres { POSTGRES } else { SQLITE });
    if postgres {
        db.batch("SELECT pg_advisory_unlock(hashtext('agent-post migrate'))")?;
    }
    result
}

fn apply(db: &mut Db, migrations: &[&str]) -> Result<(), Error> {
    db.batch(
        "CREATE TABLE IF NOT EXISTS schema_version (
             version    BIGINT PRIMARY KEY,
             applied_at TEXT NOT NULL
         )",
    )?;
    let current = db
        .query_one("SELECT coalesce(max(version), 0) FROM schema_version", &[])?
        .int(0)?;
    if current > migrations.len() as i64 {
        return Err(Error::Store(format!(
            "the database is at schema version {current}, newer than this agent-post ({}); upgrade agent-post",
            migrations.len()
        )));
    }
    for (i, sql) in migrations.iter().enumerate().skip(current as usize) {
        db.transaction(|db| {
            db.batch(sql)?;
            db.execute(
                "INSERT INTO schema_version (version, applied_at) VALUES (?1, ?2)",
                params![i as i64 + 1, now()],
            )?;
            Ok(())
        })?;
    }
    Ok(())
}
