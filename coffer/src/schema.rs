//! agent-coffer's tables and how to install them.
//!
//! agent-coffer never changes the schema while it runs. The application
//! installs it in its own migration step, as the role that owns the
//! database, with [`migrate`], or by applying [`migration_sql`] with its own
//! migration tool. Then [`grant_sql`] gives the role the application runs as
//! what it needs, and nothing more.

use tokio_postgres::Client;

use crate::Error;

/// The schema version this release of agent-coffer expects.
pub const SCHEMA_VERSION: i32 = 1;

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

/// The statements that create the schema and the table recording its version.
const PREAMBLE: &str = "
CREATE SCHEMA IF NOT EXISTS agent_coffer;
CREATE TABLE IF NOT EXISTS agent_coffer.schema_version (
    version    integer PRIMARY KEY,
    applied_at timestamptz NOT NULL DEFAULT now()
);
";

/// Creates agent-coffer's schema, or brings it up to date, on the database
/// `client` is connected to. Run it as the role that owns the schema, in
/// your migration step, never as the role your application runs as. It is
/// safe to run again: only missing versions are applied, each in a
/// transaction, and a lock keeps two migrations from running at once.
pub async fn migrate(client: &mut Client) -> Result<(), Error> {
    client
        .batch_execute("SELECT pg_advisory_lock(hashtext('agent-coffer migrate'))")
        .await?;
    let result = apply_missing(client).await;
    // Released whatever happened; the connection may be reused.
    client
        .batch_execute("SELECT pg_advisory_unlock(hashtext('agent-coffer migrate'))")
        .await?;
    result
}

async fn apply_missing(client: &mut Client) -> Result<(), Error> {
    client.batch_execute(PREAMBLE).await?;
    let current: i32 = client
        .query_one(
            "SELECT coalesce(max(version), 0) FROM agent_coffer.schema_version",
            &[],
        )
        .await?
        .get(0);
    if current > SCHEMA_VERSION {
        return Err(Error::Schema(format!(
            "the database is at version {current}, newer than this release of agent-coffer ({SCHEMA_VERSION}); upgrade agent-coffer"
        )));
    }
    for version in (current + 1)..=SCHEMA_VERSION {
        let tx = client.transaction().await?;
        tx.batch_execute(MIGRATIONS[(version - 1) as usize]).await?;
        tx.execute(
            "INSERT INTO agent_coffer.schema_version (version) VALUES ($1)",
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
        sql.push_str(&format!("\n-- agent-coffer schema version {}\n", i + 1));
        sql.push_str(migration);
        sql.push_str(&format!(
            "INSERT INTO agent_coffer.schema_version (version) VALUES ({});\n",
            i + 1
        ));
    }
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
         REVOKE INSERT, UPDATE ON agent_coffer.schema_version FROM {role};"
    )
}

/// Quotes an identifier for SQL, doubling any quote inside it.
fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
