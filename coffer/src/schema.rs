//! agent-coffer's tables and how to install them.
//!
//! agent-coffer never changes the schema while it runs. The application
//! installs it in its own migration step, as the role that owns the
//! database, with [`migrate`], or by applying [`migration_sql`] with its own
//! migration tool. Then [`grant_sql`] gives the role the application runs as
//! what it needs, and nothing more.

use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, GenericClient, Transaction};

use crate::Error;

/// The schema version this release of agent-coffer expects.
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

/// Version 1: grants.
const V1: &str = r#"
CREATE TABLE agent_coffer.grants (
    id             text PRIMARY KEY DEFAULT gen_random_uuid()::text,
    -- The secret's name in the store, never its value.
    secret         text NOT NULL,
    -- Who may use it, chosen by the application: a run of an agent.
    holder         text NOT NULL,
    -- The one tool that may use it for the holder.
    tool           text NOT NULL,
    -- Why, in the application's words, for the record.
    purpose        text NOT NULL,
    created_at     timestamptz NOT NULL DEFAULT now(),
    expires_at     timestamptz NOT NULL,
    revoked_at     timestamptz,
    revoked_reason text,
    -- How many times the grant was redeemed, and when last.
    uses           integer NOT NULL DEFAULT 0,
    last_used_at   timestamptz,
    CHECK (expires_at > created_at)
);
CREATE INDEX grants_live ON agent_coffer.grants (holder, tool, secret) WHERE revoked_at IS NULL;
"#;

/// The statements that create the schema, the table recording its version,
/// and the one row saying which releases may use it.
const PREAMBLE: &str = "
CREATE SCHEMA IF NOT EXISTS agent_coffer;
CREATE TABLE IF NOT EXISTS agent_coffer.schema_version (
    version    integer PRIMARY KEY,
    applied_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS agent_coffer.schema_readers (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    oldest   integer NOT NULL
);
";

/// Creates agent-coffer's schema, or brings it up to date, on the database
/// `client` is connected to, in one transaction of its own: every missing
/// version is applied, or none is. Run it as the role that owns the schema,
/// in your migration step, never as the role your application runs as. It
/// is safe to run again. To change agent-coffer's schema in the same
/// transaction as your own, use [`migrate_in`].
pub async fn migrate(client: &mut Client) -> Result<(), Error> {
    let tx = client.transaction().await?;
    migrate_in(&tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Brings agent-coffer's schema up to date inside `tx`, your own migration's
/// transaction: it takes effect when you commit, together with your own
/// changes, or not at all. A lock held until then keeps two migrations from
/// running at once.
///
/// A database a newer release has migrated is accepted, with nothing to
/// apply, when that release says this one may still use it
/// ([`OLDEST_READER`]); otherwise it is refused.
pub async fn migrate_in(tx: &Transaction<'_>) -> Result<(), Error> {
    tx.batch_execute("SELECT pg_advisory_xact_lock(hashtext('agent-coffer migrate'))")
        .await?;
    tx.batch_execute(PREAMBLE).await?;
    let current = installed(tx).await?;
    readable(current, oldest(tx, current).await?)?;
    for version in (current + 1)..=SCHEMA_VERSION {
        tx.batch_execute(MIGRATIONS[(version - 1) as usize]).await?;
        tx.execute(
            "INSERT INTO agent_coffer.schema_version (version) VALUES ($1)",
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
const READERS_SQL: &str = "INSERT INTO agent_coffer.schema_readers (oldest) VALUES ($1)
     ON CONFLICT (only_row) DO UPDATE SET oldest = greatest(agent_coffer.schema_readers.oldest, EXCLUDED.oldest)";

/// The version installed, 0 when none is.
async fn installed<C: GenericClient>(c: &C) -> Result<i32, Error> {
    let row = c
        .query_one(
            "SELECT coalesce(max(version), 0) FROM agent_coffer.schema_version",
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
        .query_opt("SELECT oldest FROM agent_coffer.schema_readers", &[])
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
            "the database is at version {current}, from a newer release of agent-coffer that this one ({SCHEMA_VERSION}) cannot run on; upgrade agent-coffer"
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
        sql.push_str(&format!("\n-- agent-coffer schema version {}\n", i + 1));
        sql.push_str(migration);
        sql.push_str(&format!(
            "INSERT INTO agent_coffer.schema_version (version) VALUES ({});\n",
            i + 1
        ));
    }
    sql.push_str(&format!(
        "INSERT INTO agent_coffer.schema_readers (oldest) VALUES ({OLDEST_READER})
     ON CONFLICT (only_row) DO UPDATE SET oldest = greatest(agent_coffer.schema_readers.oldest, EXCLUDED.oldest);\n"
    ));
    sql
}

/// The statements that let `role`, the role your application runs as,
/// read, add and update grants, including in tables a later migration adds.
/// It gets no DELETE: a grant is revoked, never removed, so the record of
/// who could use what stays whole. It may only read the schema version.
/// Run them as the owning role, after [`migrate`].
pub fn grant_sql(role: &str) -> String {
    let role = quote_ident(role);
    format!(
        "GRANT USAGE ON SCHEMA agent_coffer TO {role};
         GRANT SELECT, INSERT, UPDATE ON ALL TABLES IN SCHEMA agent_coffer TO {role};
         ALTER DEFAULT PRIVILEGES IN SCHEMA agent_coffer GRANT SELECT, INSERT, UPDATE ON TABLES TO {role};
         REVOKE INSERT, UPDATE ON agent_coffer.schema_version FROM {role};
         REVOKE INSERT, UPDATE ON agent_coffer.schema_readers FROM {role};"
    )
}

/// Quotes an identifier for SQL, doubling any quote inside it.
fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
