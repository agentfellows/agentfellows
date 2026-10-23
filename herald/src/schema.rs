//! agent-herald's tables, how to install them, and the check the worker
//! makes before it starts.
//!
//! The worker never changes the schema. The application installs it in its
//! own migration step, as the role that owns the database, with [`migrate`],
//! or by applying [`migration_sql`] with its own migration tool. Then
//! [`grant_sql`] gives the role the application runs as what it needs.

use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, GenericClient, Transaction};

use crate::Error;

/// The schema version this release of agent-herald expects.
pub const SCHEMA_VERSION: i32 = 1;

/// The schema version a release must know to use a database this release
/// has migrated. Migrations only add tables, columns and indexes, so the
/// release before a migration still runs on the schema after it, and an
/// application can go back a release without touching its database. Raise
/// it only with a migration that takes away something an older release
/// uses, a release after the code stopped using it. Releases before this
/// rule refuse any newer schema, so it starts at this release's version.
pub const OLDEST_READER: i32 = 1;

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

/// The statements that create the schema, the table recording its version,
/// and the one row saying which releases may use it.
const PREAMBLE: &str = "
CREATE SCHEMA IF NOT EXISTS agent_herald;
CREATE TABLE IF NOT EXISTS agent_herald.schema_version (
    version    integer PRIMARY KEY,
    applied_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS agent_herald.schema_readers (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    oldest   integer NOT NULL
);
";

/// Creates agent-herald's schema, or brings it up to date, on the database
/// `client` is connected to, in one transaction of its own: every missing
/// version is applied, or none is. Run it as the role that owns the schema,
/// in your migration step, never as the role your application runs as. It
/// is safe to run again. To change agent-herald's schema in the same
/// transaction as your own, use [`migrate_in`].
pub async fn migrate(client: &mut Client) -> Result<(), Error> {
    let tx = client.transaction().await?;
    migrate_in(&tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Brings agent-herald's schema up to date inside `tx`, your own migration's
/// transaction: it takes effect when you commit, together with your own
/// changes, or not at all. A lock held until then keeps two migrations from
/// running at once.
///
/// A database a newer release has migrated is accepted, with nothing to
/// apply, when that release says this one may still use it
/// ([`OLDEST_READER`]); otherwise it is refused.
pub async fn migrate_in(tx: &Transaction<'_>) -> Result<(), Error> {
    tx.batch_execute("SELECT pg_advisory_xact_lock(hashtext('agent-herald migrate'))")
        .await?;
    tx.batch_execute(PREAMBLE).await?;
    let current = installed(tx).await?;
    readable(current, oldest(tx, current).await?)?;
    for version in (current + 1)..=SCHEMA_VERSION {
        tx.batch_execute(MIGRATIONS[(version - 1) as usize]).await?;
        tx.execute(
            "INSERT INTO agent_herald.schema_version (version) VALUES ($1)",
            &[&version],
        )
        .await?;
    }
    if current < SCHEMA_VERSION {
        // Only ever raised, so an older release migrating after a newer one
        // leaves the newer one's mark as it is.
        tx.execute(READERS_SQL, &[&OLDEST_READER]).await?;
    }
    Ok(())
}

/// Records the oldest release allowed, never lowering it.
const READERS_SQL: &str = "INSERT INTO agent_herald.schema_readers (oldest) VALUES ($1)
     ON CONFLICT (only_row) DO UPDATE SET oldest = greatest(agent_herald.schema_readers.oldest, EXCLUDED.oldest)";

/// The version installed, 0 when none is.
async fn installed<C: GenericClient>(c: &C) -> Result<i32, Error> {
    let row = c
        .query_one(
            "SELECT coalesce(max(version), 0) FROM agent_herald.schema_version",
            &[],
        )
        .await?;
    Ok(row.get(0))
}

/// The oldest version a release must know to use this database. A database
/// migrated before releases recorded it has no row, and only a release that
/// knows its own version may use it.
async fn oldest<C: GenericClient>(c: &C, current: i32) -> Result<i32, Error> {
    match c
        .query_opt("SELECT oldest FROM agent_herald.schema_readers", &[])
        .await
    {
        Ok(row) => Ok(row.map(|r| r.get(0)).unwrap_or(current)),
        Err(e) if e.code() == Some(&SqlState::UNDEFINED_TABLE) => Ok(current),
        Err(e) => Err(e.into()),
    }
}

/// Refuses a database this release is too old to use.
fn readable(current: i32, oldest: i32) -> Result<(), Error> {
    if oldest > SCHEMA_VERSION {
        return Err(Error::Schema(format!(
            "the database is at version {current}, from a newer release of agent-herald that this one ({SCHEMA_VERSION}) cannot run on; upgrade agent-herald"
        )));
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
    sql.push_str(&format!(
        "INSERT INTO agent_herald.schema_readers (oldest) VALUES ({OLDEST_READER})
     ON CONFLICT (only_row) DO UPDATE SET oldest = greatest(agent_herald.schema_readers.oldest, EXCLUDED.oldest);\n"
    ));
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
         GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA agent_herald TO {role};
         REVOKE INSERT, UPDATE ON agent_herald.schema_readers FROM {role};"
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
    // A newer release's schema is fine when it says this release may use it.
    readable(version, oldest(client, version).await?)
}
