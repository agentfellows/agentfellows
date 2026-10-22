//! agent-herald's tables, how to install them, and the check the worker
//! makes before it starts.
//!
//! The worker never changes the schema. The application installs it in its
//! own migration step, as the role that owns the database, with [`migrate`],
//! or by applying [`migration_sql`] with its own migration tool. Then
//! [`grant_sql`] gives the role the application runs as what it needs.

use tokio_postgres::Client;
use tokio_postgres::error::SqlState;

use crate::Error;

/// The schema version this release of agent-herald expects.
pub const SCHEMA_VERSION: i32 = 1;

/// The schema's changes, in order. Version n is `MIGRATIONS[n - 1]`.
pub const MIGRATIONS: &[&str] = &[V1];

/// Version 1: the first version (RFC 0001).
const V1: &str = r#"
-- The people told, by the names the application gives them. Times are
-- 'HH:MM' in the recipient's time zone.
CREATE TABLE agent_herald.recipients (
    name       text PRIMARY KEY,
    time_zone  text NOT NULL DEFAULT 'UTC',
    quiet_from text,
    quiet_to   text,
    digest_at  text NOT NULL DEFAULT '08:00',
    created_at timestamptz NOT NULL DEFAULT now(),
    CHECK ((quiet_from IS NULL) = (quiet_to IS NULL))
);

-- Where each recipient is reached: a channel the application registers,
-- and the address that channel needs, such as a topic or a device.
CREATE TABLE agent_herald.recipient_channels (
    recipient text NOT NULL REFERENCES agent_herald.recipients (name) ON DELETE CASCADE,
    channel   text NOT NULL,
    address   text NOT NULL DEFAULT '',
    PRIMARY KEY (recipient, channel)
);

-- When a notice is sent. The first rule by position that matches decides;
-- a NULL kind or severity matches any.
CREATE TABLE agent_herald.rules (
    position             integer PRIMARY KEY,
    kind                 text,
    severity             text CHECK (severity IN ('info', 'action', 'urgent')),
    mode                 text NOT NULL CHECK (mode IN ('now', 'held', 'digest')),
    repeat_after_seconds integer NOT NULL DEFAULT 3600 CHECK (repeat_after_seconds >= 0)
);

-- The outbox. The application inserts; the worker routes.
CREATE TABLE agent_herald.notices (
    id              bigserial PRIMARY KEY,
    kind            text NOT NULL,
    severity        text NOT NULL CHECK (severity IN ('info', 'action', 'urgent')),
    title           text NOT NULL,
    body            text NOT NULL DEFAULT '',
    link            text,
    -- NULL until routed, then the recipient it went to.
    recipient       text,
    key             text,
    status          text NOT NULL DEFAULT 'new' CHECK (status IN ('new', 'routed', 'suppressed')),
    mode            text CHECK (mode IN ('now', 'held', 'digest')),
    created_at      timestamptz NOT NULL DEFAULT now(),
    routed_at       timestamptz,
    acknowledged_at timestamptz
);
CREATE INDEX notices_new ON agent_herald.notices (id) WHERE status = 'new';
CREATE INDEX notices_key ON agent_herald.notices (recipient, key, routed_at) WHERE key IS NOT NULL;

-- What one channel was given: one notice, or a digest of several.
CREATE TABLE agent_herald.messages (
    id              bigserial PRIMARY KEY,
    recipient       text NOT NULL,
    channel         text NOT NULL,
    address         text NOT NULL,
    digest          boolean NOT NULL,
    severity        text NOT NULL CHECK (severity IN ('info', 'action', 'urgent')),
    title           text NOT NULL,
    body            text NOT NULL,
    link            text,
    status          text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'sent', 'failed')),
    attempts        integer NOT NULL DEFAULT 0,
    next_attempt_at timestamptz NOT NULL,
    last_error      text,
    created_at      timestamptz NOT NULL DEFAULT now(),
    sent_at         timestamptz
);
CREATE INDEX messages_due ON agent_herald.messages (next_attempt_at) WHERE status = 'pending';
CREATE INDEX messages_feed ON agent_herald.messages (recipient, channel, id) WHERE status = 'sent';

-- One notice for one of its recipient's channels, and when it is due.
CREATE TABLE agent_herald.deliveries (
    id         bigserial PRIMARY KEY,
    notice_id  bigint NOT NULL REFERENCES agent_herald.notices (id),
    recipient  text NOT NULL,
    channel    text NOT NULL,
    address    text NOT NULL,
    mode       text NOT NULL CHECK (mode IN ('now', 'held', 'digest')),
    due_at     timestamptz NOT NULL,
    status     text NOT NULL DEFAULT 'pending' CHECK (status IN ('pending', 'composed', 'cancelled')),
    message_id bigint REFERENCES agent_herald.messages (id)
);
CREATE INDEX deliveries_due ON agent_herald.deliveries (due_at) WHERE status = 'pending';
CREATE INDEX deliveries_notice ON agent_herald.deliveries (notice_id);
CREATE INDEX deliveries_message ON agent_herald.deliveries (message_id);

-- Every try to send a message. A NULL error: the channel accepted it.
CREATE TABLE agent_herald.attempts (
    id         bigserial PRIMARY KEY,
    message_id bigint NOT NULL REFERENCES agent_herald.messages (id),
    at         timestamptz NOT NULL,
    error      text
);
CREATE INDEX attempts_message ON agent_herald.attempts (message_id);
"#;

/// The statements that create the schema and the table recording its version.
const PREAMBLE: &str = "
CREATE SCHEMA IF NOT EXISTS agent_herald;
CREATE TABLE IF NOT EXISTS agent_herald.schema_version (
    version    integer PRIMARY KEY,
    applied_at timestamptz NOT NULL DEFAULT now()
);
";

/// Creates agent-herald's schema, or brings it up to date, on the database
/// `client` is connected to. Run it as the role that owns the schema, in your
/// migration step, never as the role your application runs as. It is safe to
/// run again: only missing versions are applied, each in a transaction, and a
/// lock keeps two migrations from running at once.
pub async fn migrate(client: &mut Client) -> Result<(), Error> {
    client
        .batch_execute("SELECT pg_advisory_lock(hashtext('agent-herald migrate'))")
        .await?;
    let result = apply_missing(client).await;
    // Released whatever happened; the connection may be reused.
    client
        .batch_execute("SELECT pg_advisory_unlock(hashtext('agent-herald migrate'))")
        .await?;
    result
}

async fn apply_missing(client: &mut Client) -> Result<(), Error> {
    client.batch_execute(PREAMBLE).await?;
    let current: i32 = client
        .query_one(
            "SELECT coalesce(max(version), 0) FROM agent_herald.schema_version",
            &[],
        )
        .await?
        .get(0);
    if current > SCHEMA_VERSION {
        return Err(Error::Schema(format!(
            "the database is at version {current}, newer than this release of agent-herald ({SCHEMA_VERSION}); upgrade agent-herald"
        )));
    }
    for version in (current + 1)..=SCHEMA_VERSION {
        let tx = client.transaction().await?;
        tx.batch_execute(MIGRATIONS[(version - 1) as usize]).await?;
        tx.execute(
            "INSERT INTO agent_herald.schema_version (version) VALUES ($1)",
            &[&version],
        )
        .await?;
        tx.commit().await?;
    }
    Ok(())
}

/// The SQL [`migrate`] would run on an empty database, as one script, for
/// migration tools that apply plain SQL. For an existing installation, use
/// [`migrate`], which applies only what is missing.
pub fn migration_sql() -> String {
    let mut sql = String::from(PREAMBLE);
    for (i, migration) in MIGRATIONS.iter().enumerate() {
        sql.push_str(&format!("\n-- agent-herald schema version {}\n", i + 1));
        sql.push_str(migration);
        sql.push_str(&format!(
            "INSERT INTO agent_herald.schema_version (version) VALUES ({});\n",
            i + 1
        ));
    }
    sql
}

/// The statements that let `role`, the role your application runs as, read,
/// insert and update rows in agent-herald's schema. It may delete only a
/// recipient's channels and the rules, which are settings: notices and
/// what was sent are a record. Run them as the owning role, after
/// [`migrate`].
pub fn grant_sql(role: &str) -> String {
    let role = quote_ident(role);
    format!(
        "GRANT USAGE ON SCHEMA agent_herald TO {role};
         GRANT SELECT, INSERT, UPDATE ON ALL TABLES IN SCHEMA agent_herald TO {role};
         GRANT DELETE ON agent_herald.recipient_channels, agent_herald.rules TO {role};
         GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA agent_herald TO {role};"
    )
}

/// Quotes an identifier for SQL, doubling any quote inside it.
fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Confirms the schema is installed at the version this release expects. It
/// only reads, so it works as the application's role.
pub(crate) async fn check(client: &Client) -> Result<(), Error> {
    let row = client
        .query_one(
            "SELECT coalesce(max(version), 0) FROM agent_herald.schema_version",
            &[],
        )
        .await;
    let version: i32 = match row {
        Ok(row) => row.get(0),
        Err(e)
            if e.code() == Some(&SqlState::UNDEFINED_TABLE)
                || e.code() == Some(&SqlState::INVALID_SCHEMA_NAME) =>
        {
            return Err(Error::Schema(
                "not installed; run agent_herald::migrate, or apply agent_herald::migration_sql(), as the role that owns the database".into(),
            ));
        }
        Err(e) if e.code() == Some(&SqlState::INSUFFICIENT_PRIVILEGE) => {
            return Err(Error::Schema(
                "this role cannot read agent-herald's tables; apply agent_herald::grant_sql for it"
                    .into(),
            ));
        }
        Err(e) => return Err(Error::Database(e)),
    };
    if version < SCHEMA_VERSION {
        return Err(Error::Schema(format!(
            "at version {version}, and this release needs {SCHEMA_VERSION}; run agent_herald::migrate"
        )));
    }
    if version > SCHEMA_VERSION {
        return Err(Error::Schema(format!(
            "at version {version}, newer than this release of agent-herald ({SCHEMA_VERSION}); upgrade agent-herald"
        )));
    }
    Ok(())
}
