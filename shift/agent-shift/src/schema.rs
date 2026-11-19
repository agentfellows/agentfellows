//! agent-shift's tables, how to install them, and the check the runtime
//! makes before it starts.
//!
//! The runtime never changes the schema. The application installs it in its
//! own migration step, as the role that owns the database, with [`migrate`],
//! or by applying [`migration_sql`] with its own migration tool. Then
//! [`grant_sql`] gives the role the application runs as rows only.

use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, GenericClient, Transaction};

use crate::Error;

/// The schema version this release of agent-shift expects.
pub const SCHEMA_VERSION: i32 = 4;

/// The schema version a release must know to use a database this release
/// has migrated. Migrations only add tables, columns and indexes, so the
/// release before a migration still runs on the schema after it, and an
/// application can go back a release without touching its database. Raise
/// it only with a migration that takes away something an older release
/// uses, a release after the code stopped using it. Releases before this
/// rule refuse any newer schema, so it starts at this release's version.
///
/// Version 3 raised it, before any tagged release: lanes move when an
/// agent is due from `agents` to `lanes`, and a release that reads
/// `agents.due_at` would never start a lane's shift.
pub const OLDEST_READER: i32 = 3;

/// The schema's changes, in order. Version n is `MIGRATIONS[n - 1]`.
pub const MIGRATIONS: &[&str] = &[V1, V2, V3, V4];

/// Version 1: agents, shifts and wakes (RFC 0002).
const V1: &str = r#"
CREATE TABLE agent_shift.agents (
    id            text PRIMARY KEY,
    paused        boolean NOT NULL DEFAULT false,
    paused_reason text,
    -- When the oldest unanswered wake arrived. Cleared when a shift claims it.
    pending_since timestamptz,
    -- When the agent's next shift may start. NULL: nothing to do.
    due_at        timestamptz,
    created_at    timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX agents_due ON agent_shift.agents (due_at) WHERE due_at IS NOT NULL;

CREATE TABLE agent_shift.shifts (
    id            text PRIMARY KEY,
    agent         text NOT NULL REFERENCES agent_shift.agents (id),
    status        text NOT NULL CHECK (status IN
                      ('running', 'done', 'failed', 'refused', 'deferred', 'waiting', 'cancelled')),
    -- Raised each time another worker takes the shift over.
    attempt       integer NOT NULL DEFAULT 1,
    -- A running shift whose lease has passed belongs to a worker that stopped.
    lease_until   timestamptz,
    gate_decision text CHECK (gate_decision IN ('allow', 'refuse', 'retry', 'error')),
    gate_reason   text,
    outcome       jsonb,
    wait_key      text,
    created_at    timestamptz NOT NULL DEFAULT now(),
    started_at    timestamptz NOT NULL DEFAULT now(),
    ended_at      timestamptz
);
-- The database itself refuses a second running shift for one agent.
CREATE UNIQUE INDEX shifts_one_running ON agent_shift.shifts (agent) WHERE status = 'running';
CREATE INDEX shifts_lease ON agent_shift.shifts (lease_until) WHERE status = 'running';
CREATE INDEX shifts_agent ON agent_shift.shifts (agent, created_at);

CREATE TABLE agent_shift.wakes (
    id         bigserial PRIMARY KEY,
    agent      text NOT NULL REFERENCES agent_shift.agents (id),
    source     text NOT NULL,
    reason     jsonb NOT NULL DEFAULT 'null',
    dedup_key  text,
    shift_id   text REFERENCES agent_shift.shifts (id),
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX wakes_dedup ON agent_shift.wakes (agent, dedup_key) WHERE dedup_key IS NOT NULL;
CREATE INDEX wakes_unanswered ON agent_shift.wakes (agent, id) WHERE shift_id IS NULL;
CREATE INDEX wakes_shift ON agent_shift.wakes (shift_id);
"#;

/// Version 2: waits, signals, timers and schedules (RFC 0002, M2).
const V2: &str = r#"
-- A shift that ended waiting for a signal. History is kept: a wait ends
-- signalled or timed out, and only one wait per key is open at a time.
CREATE TABLE agent_shift.waits (
    id         bigserial PRIMARY KEY,
    key        text NOT NULL,
    agent      text NOT NULL REFERENCES agent_shift.agents (id),
    shift_id   text NOT NULL REFERENCES agent_shift.shifts (id),
    timeout_at timestamptz,
    status     text NOT NULL DEFAULT 'open' CHECK (status IN ('open', 'signalled', 'timed_out')),
    created_at timestamptz NOT NULL DEFAULT now(),
    ended_at   timestamptz
);
CREATE UNIQUE INDEX waits_open_key ON agent_shift.waits (key) WHERE status = 'open';
CREATE INDEX waits_timeout ON agent_shift.waits (timeout_at) WHERE status = 'open' AND timeout_at IS NOT NULL;

-- A signal sent before its wait existed, kept until a wait takes it.
CREATE TABLE agent_shift.signals (
    key        text PRIMARY KEY,
    payload    jsonb NOT NULL DEFAULT 'null',
    created_at timestamptz NOT NULL DEFAULT now()
);

-- One-off timers. owner 'agent' marks a timer an agent set for itself.
CREATE TABLE agent_shift.timers (
    agent      text NOT NULL REFERENCES agent_shift.agents (id),
    key        text NOT NULL,
    fire_at    timestamptz NOT NULL,
    source     text NOT NULL,
    reason     jsonb NOT NULL DEFAULT 'null',
    owner      text NOT NULL CHECK (owner IN ('app', 'agent')),
    created_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (agent, key)
);
CREATE INDEX timers_due ON agent_shift.timers (fire_at);

-- Recurring schedules: a cron expression in a time zone, or an interval.
CREATE TABLE agent_shift.schedules (
    agent       text NOT NULL REFERENCES agent_shift.agents (id),
    key         text NOT NULL,
    cron        text,
    time_zone   text NOT NULL DEFAULT 'UTC',
    interval_ms bigint CHECK (interval_ms > 0),
    backfill    text NOT NULL CHECK (backfill IN ('skip', 'all')),
    next_at     timestamptz NOT NULL,
    ends_at     timestamptz,
    remaining   integer CHECK (remaining > 0),
    reason      jsonb NOT NULL DEFAULT 'null',
    owner       text NOT NULL CHECK (owner IN ('app', 'agent')),
    created_at  timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (agent, key),
    CHECK ((cron IS NULL) <> (interval_ms IS NULL))
);
CREATE INDEX schedules_due ON agent_shift.schedules (next_at);
"#;

/// Version 3: lanes (RFC 0003). A lane is one piece of an agent's work,
/// such as one conversation, and has one shift at a time; an agent's lanes
/// run side by side. The lane '' is the agent's own, which every wake used
/// before, so an application that names no lane keeps one shift per agent.
const V3: &str = r#"
CREATE TABLE agent_shift.lanes (
    agent         text NOT NULL REFERENCES agent_shift.agents (id),
    lane          text NOT NULL,
    -- When the lane's oldest unanswered wake arrived. Cleared when a shift claims it.
    pending_since timestamptz,
    -- When the lane's next shift may start. NULL: nothing to do.
    due_at        timestamptz,
    PRIMARY KEY (agent, lane)
);
CREATE INDEX lanes_due ON agent_shift.lanes (due_at) WHERE due_at IS NOT NULL;

ALTER TABLE agent_shift.wakes ADD COLUMN lane text NOT NULL DEFAULT '';
ALTER TABLE agent_shift.shifts ADD COLUMN lane text NOT NULL DEFAULT '';
ALTER TABLE agent_shift.waits ADD COLUMN lane text NOT NULL DEFAULT '';
ALTER TABLE agent_shift.timers ADD COLUMN lane text NOT NULL DEFAULT '';
ALTER TABLE agent_shift.schedules ADD COLUMN lane text NOT NULL DEFAULT '';

-- What was due on an agent is due on its own lane.
INSERT INTO agent_shift.lanes (agent, lane, pending_since, due_at)
    SELECT id, '', pending_since, due_at FROM agent_shift.agents
    WHERE pending_since IS NOT NULL OR due_at IS NOT NULL;
UPDATE agent_shift.agents SET pending_since = NULL, due_at = NULL
    WHERE pending_since IS NOT NULL OR due_at IS NOT NULL;

-- The database itself refuses a second running shift on one lane.
DROP INDEX agent_shift.shifts_one_running;
CREATE UNIQUE INDEX shifts_one_running ON agent_shift.shifts (agent, lane) WHERE status = 'running';
CREATE INDEX wakes_unanswered_lane ON agent_shift.wakes (agent, lane, id) WHERE shift_id IS NULL;
"#;

/// Version 4: keyed limits and priority (RFC 0003). Only adds: a release
/// that knows version 3 runs on it, without the limits.
const V4: &str = r#"
-- A limit: at most `places` shifts at once among those that fall under `key`.
CREATE TABLE agent_shift.limits (
    key        text PRIMARY KEY,
    places     integer NOT NULL CHECK (places > 0),
    updated_at timestamptz NOT NULL DEFAULT now()
);

-- What a lane's shifts fall under, and how urgent they are: set by the
-- wakes that name them, and kept for wakes that do not, such as a signal.
ALTER TABLE agent_shift.lanes ADD COLUMN limits text[] NOT NULL DEFAULT '{}';
ALTER TABLE agent_shift.lanes ADD COLUMN priority smallint NOT NULL DEFAULT 0;
-- Why a due lane has not started: the limit that is full.
ALTER TABLE agent_shift.lanes ADD COLUMN waiting_for text;
-- The limits a shift holds a place in while it runs.
ALTER TABLE agent_shift.shifts ADD COLUMN limits text[] NOT NULL DEFAULT '{}';

CREATE INDEX lanes_due_first ON agent_shift.lanes (priority DESC, due_at) WHERE due_at IS NOT NULL;
"#;

/// The statements that create the schema, the table recording its version,
/// and the one row saying which releases may use it.
const PREAMBLE: &str = "
CREATE SCHEMA IF NOT EXISTS agent_shift;
CREATE TABLE IF NOT EXISTS agent_shift.schema_version (
    version    integer PRIMARY KEY,
    applied_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS agent_shift.schema_readers (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    oldest   integer NOT NULL
);
";

/// Creates agent-shift's schema, or brings it up to date, on the database
/// `client` is connected to, in one transaction of its own: every missing
/// version is applied, or none is. Run it as the role that owns the schema,
/// in your migration step, never as the role your application runs as. It
/// is safe to run again. To change agent-shift's schema in the same
/// transaction as your own, use [`migrate_in`].
pub async fn migrate(client: &mut Client) -> Result<(), Error> {
    let tx = client.transaction().await?;
    migrate_in(&tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Brings agent-shift's schema up to date inside `tx`, your own migration's
/// transaction: it takes effect when you commit, together with your own
/// changes, or not at all. A lock held until then keeps two migrations from
/// running at once.
///
/// A database a newer release has migrated is accepted, with nothing to
/// apply, when that release says this one may still use it
/// ([`OLDEST_READER`]); otherwise it is refused.
pub async fn migrate_in(tx: &Transaction<'_>) -> Result<(), Error> {
    tx.batch_execute("SELECT pg_advisory_xact_lock(hashtext('agent-shift migrate'))")
        .await?;
    tx.batch_execute(PREAMBLE).await?;
    let current = installed(tx).await?;
    readable(current, oldest(tx, current).await?)?;
    for version in (current + 1)..=SCHEMA_VERSION {
        tx.batch_execute(MIGRATIONS[(version - 1) as usize]).await?;
        tx.execute(
            "INSERT INTO agent_shift.schema_version (version) VALUES ($1)",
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
const READERS_SQL: &str = "INSERT INTO agent_shift.schema_readers (oldest) VALUES ($1)
     ON CONFLICT (only_row) DO UPDATE SET oldest = greatest(agent_shift.schema_readers.oldest, EXCLUDED.oldest)";

/// The version installed, 0 when none is.
async fn installed<C: GenericClient>(c: &C) -> Result<i32, Error> {
    let row = c
        .query_one(
            "SELECT coalesce(max(version), 0) FROM agent_shift.schema_version",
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
        .query_opt("SELECT oldest FROM agent_shift.schema_readers", &[])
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
            "the database is at version {current}, from a newer release of agent-shift that this one ({SCHEMA_VERSION}) cannot run on; upgrade agent-shift"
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
        sql.push_str(&format!("\n-- agent-shift schema version {}\n", i + 1));
        sql.push_str(migration);
        sql.push_str(&format!(
            "INSERT INTO agent_shift.schema_version (version) VALUES ({});\n",
            i + 1
        ));
    }
    sql.push_str(&format!(
        "INSERT INTO agent_shift.schema_readers (oldest) VALUES ({OLDEST_READER})
     ON CONFLICT (only_row) DO UPDATE SET oldest = greatest(agent_shift.schema_readers.oldest, EXCLUDED.oldest);\n"
    ));
    sql
}

/// The statements that let `role`, the role your application runs as, read
/// and write rows in agent-shift's schema, including tables a later
/// migration adds, and nothing more. Run them as the owning role, after
/// [`migrate`].
pub fn grant_sql(role: &str) -> String {
    let role = quote_ident(role);
    format!(
        "GRANT USAGE ON SCHEMA agent_shift TO {role};
         GRANT SELECT, INSERT, UPDATE, DELETE ON ALL TABLES IN SCHEMA agent_shift TO {role};
         GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA agent_shift TO {role};
         ALTER DEFAULT PRIVILEGES IN SCHEMA agent_shift GRANT SELECT, INSERT, UPDATE, DELETE ON TABLES TO {role};
         ALTER DEFAULT PRIVILEGES IN SCHEMA agent_shift GRANT USAGE, SELECT ON SEQUENCES TO {role};
         REVOKE INSERT, UPDATE, DELETE ON agent_shift.schema_readers FROM {role};"
    )
}

/// Quotes an identifier for SQL, doubling any quote inside it.
fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// Confirms the schema is installed at the version this release expects. It
/// only reads, so it works as the runtime role.
pub(crate) async fn check(client: &Client) -> Result<(), Error> {
    let row = client
        .query_one(
            "SELECT coalesce(max(version), 0) FROM agent_shift.schema_version",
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
                "not installed; run agent_shift::migrate, or apply agent_shift::migration_sql(), as the role that owns the database".into(),
            ));
        }
        Err(e) if e.code() == Some(&SqlState::INSUFFICIENT_PRIVILEGE) => {
            return Err(Error::Schema(
                "this role cannot read agent-shift's tables; apply agent_shift::grant_sql for it"
                    .into(),
            ));
        }
        Err(e) => return Err(Error::Database(e)),
    };
    if version < SCHEMA_VERSION {
        return Err(Error::Schema(format!(
            "at version {version}, and this release needs {SCHEMA_VERSION}; run agent_shift::migrate"
        )));
    }
    // A newer release's schema is fine when it says this release may use it.
    readable(version, oldest(client, version).await?)
}
