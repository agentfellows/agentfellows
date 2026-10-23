//! agent-lore's tables on Postgres, and how to install them.
//!
//! The application installs the schema in its own migration step, as the
//! role that owns the database, with [`migrate`] or by applying
//! [`migration_sql`] with its own tool. Then [`grant_sql`] gives the role
//! the application runs as what it needs, and no more.

use tokio_postgres::error::SqlState;
use tokio_postgres::{Client, GenericClient, Transaction};

use crate::Error;

/// The schema version this release of agent-lore expects.
pub const SCHEMA_VERSION: i32 = 4;

/// The schema version a release must know to use a database this release
/// has migrated. Migrations only add tables, columns and indexes, so the
/// release before a migration still runs on the schema after it, and an
/// application can go back a release without touching its database. Raise
/// it only with a migration that takes away something an older release
/// uses, a release after the code stopped using it. Releases before this
/// rule refuse any newer schema, so it starts at this release's version.
pub const OLDEST_READER: i32 = 4;

/// The schema's changes, in order. Version n is `MIGRATIONS[n - 1]`.
pub const MIGRATIONS: &[&str] = &[V1, V2, V3, V4];

/// Version 1: records, their versions, and row-level security (RFC 0001).
const V1: &str = r#"
-- One row per record. Its text is the latest version's; `norm` is the text
-- in lower case with spacing made single, to find duplicates. Both are
-- NULL once the record is forgotten.
CREATE TABLE agent_lore.records (
    id           bigserial PRIMARY KEY,
    scope        text NOT NULL,
    kind         text NOT NULL CHECK (kind IN ('fact', 'lesson', 'preference', 'episode')),
    thread       text,
    trust        text NOT NULL CHECK (trust IN ('trusted', 'untrusted')),
    source       text,
    text         text,
    norm         text,
    version      integer NOT NULL DEFAULT 1,
    status       text NOT NULL DEFAULT 'active' CHECK (status IN ('active', 'replaced', 'forgotten')),
    replaced_by  bigint REFERENCES agent_lore.records (id),
    created_at   timestamptz NOT NULL DEFAULT now(),
    updated_at   timestamptz NOT NULL DEFAULT now(),
    last_used_at timestamptz,
    uses         integer NOT NULL DEFAULT 0,
    forgotten_at timestamptz,
    forgotten_by text,
    -- For full-text search, in English: "citing" finds "cite".
    search       tsvector GENERATED ALWAYS AS (to_tsvector('english', coalesce(text, ''))) STORED,
    CHECK ((status = 'forgotten') = (text IS NULL))
);
-- One active record per text in a scope: a duplicate is found, not written.
CREATE UNIQUE INDEX records_same_text ON agent_lore.records (scope, norm) WHERE status = 'active';
CREATE INDEX records_scope ON agent_lore.records (scope, id) WHERE status = 'active';
CREATE INDEX records_thread ON agent_lore.records (scope, thread, id) WHERE status = 'active';
CREATE INDEX records_search ON agent_lore.records USING gin (search);

-- Every version of every record, so what an agent was shown can be read
-- later as it was. The scope is repeated here for row-level security.
CREATE TABLE agent_lore.versions (
    record_id  bigint NOT NULL REFERENCES agent_lore.records (id),
    version    integer NOT NULL,
    scope      text NOT NULL,
    text       text,
    trust      text NOT NULL CHECK (trust IN ('trusted', 'untrusted')),
    written_at timestamptz NOT NULL DEFAULT now(),
    written_by text,
    PRIMARY KEY (record_id, version)
);

-- Row-level security (ADR 0003): a connection sees only the scopes agent-lore
-- set for its transaction, in the setting agent_lore.scopes, one per line.
-- With no setting it sees nothing. Every query also names its scopes; this
-- is the second lock, for a query that forgot to. FORCE applies it to the
-- tables' owner too.
ALTER TABLE agent_lore.records ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_lore.records FORCE ROW LEVEL SECURITY;
CREATE POLICY in_scopes ON agent_lore.records
    USING (scope = ANY (string_to_array(current_setting('agent_lore.scopes', true), E'\n')))
    WITH CHECK (scope = ANY (string_to_array(current_setting('agent_lore.scopes', true), E'\n')));
ALTER TABLE agent_lore.versions ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_lore.versions FORCE ROW LEVEL SECURITY;
CREATE POLICY in_scopes ON agent_lore.versions
    USING (scope = ANY (string_to_array(current_setting('agent_lore.scopes', true), E'\n')))
    WITH CHECK (scope = ANY (string_to_array(current_setting('agent_lore.scopes', true), E'\n')));
"#;

/// Version 2: the pack log (RFC 0001 step 2).
const V2: &str = r#"
-- What each run was given. The pack's text is not kept, only its hash, so
-- a forgotten record leaves no copy here.
CREATE TABLE agent_lore.packs (
    id         bigserial PRIMARY KEY,
    run        text NOT NULL,
    scopes     text[] NOT NULL,
    tokens     integer NOT NULL,
    hash       text NOT NULL,
    untrusted  boolean NOT NULL,
    created_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX packs_run ON agent_lore.packs (run, id);

-- Each record of a pack, at the version the run was shown.
CREATE TABLE agent_lore.pack_records (
    pack_id   bigint NOT NULL REFERENCES agent_lore.packs (id),
    position  integer NOT NULL,
    part      text NOT NULL CHECK (part IN ('thread', 'relevant')),
    record_id bigint NOT NULL,
    version   integer NOT NULL,
    scope     text NOT NULL,
    PRIMARY KEY (pack_id, position),
    FOREIGN KEY (record_id, version) REFERENCES agent_lore.versions (record_id, version)
);

-- A pack is seen only by a transaction allowed every scope it was drawn from.
ALTER TABLE agent_lore.packs ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_lore.packs FORCE ROW LEVEL SECURITY;
CREATE POLICY in_scopes ON agent_lore.packs
    USING (scopes <@ string_to_array(current_setting('agent_lore.scopes', true), E'\n'))
    WITH CHECK (scopes <@ string_to_array(current_setting('agent_lore.scopes', true), E'\n'));
ALTER TABLE agent_lore.pack_records ENABLE ROW LEVEL SECURITY;
ALTER TABLE agent_lore.pack_records FORCE ROW LEVEL SECURITY;
CREATE POLICY in_scopes ON agent_lore.pack_records
    USING (scope = ANY (string_to_array(current_setting('agent_lore.scopes', true), E'\n')))
    WITH CHECK (scope = ANY (string_to_array(current_setting('agent_lore.scopes', true), E'\n')));
"#;

/// Version 3: row-level security binds the application's role, not the
/// tables' owner, so the owner can back the tables up (ADR 0005).
const V3: &str = r#"
-- Forced, the policies applied to the owner too, and pg_dump run as the
-- owner failed: "query would be affected by row-level security policy".
-- The application's role is not the owner, so the policies still bind it.
ALTER TABLE agent_lore.records NO FORCE ROW LEVEL SECURITY;
ALTER TABLE agent_lore.versions NO FORCE ROW LEVEL SECURITY;
ALTER TABLE agent_lore.packs NO FORCE ROW LEVEL SECURITY;
ALTER TABLE agent_lore.pack_records NO FORCE ROW LEVEL SECURITY;
"#;

/// Version 4: promotion (RFC 0001 step 5): a shared record links back to
/// the one it was promoted from, and keeps who promoted it.
const V4: &str = r#"
ALTER TABLE agent_lore.records ADD COLUMN promoted_from bigint REFERENCES agent_lore.records (id);
ALTER TABLE agent_lore.records ADD COLUMN promoted_by text;
"#;

/// The statements that create the schema, the table recording its version,
/// and the one row saying which releases may use it.
const PREAMBLE: &str = "
CREATE SCHEMA IF NOT EXISTS agent_lore;
CREATE TABLE IF NOT EXISTS agent_lore.schema_version (
    version    integer PRIMARY KEY,
    applied_at timestamptz NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS agent_lore.schema_readers (
    only_row boolean PRIMARY KEY DEFAULT true CHECK (only_row),
    oldest   integer NOT NULL
);
";

/// Creates agent-lore's schema, or brings it up to date, on the database
/// `client` is connected to, in one transaction of its own: every missing
/// version is applied, or none is. Run it as the role that owns the schema,
/// in your migration step, never as the role your application runs as. It
/// is safe to run again. To change agent-lore's schema in the same
/// transaction as your own, use [`migrate_in`].
pub async fn migrate(client: &mut Client) -> Result<(), Error> {
    let tx = client.transaction().await?;
    migrate_in(&tx).await?;
    tx.commit().await?;
    Ok(())
}

/// Brings agent-lore's schema up to date inside `tx`, your own migration's
/// transaction: it takes effect when you commit, together with your own
/// changes, or not at all. A lock held until then keeps two migrations from
/// running at once.
///
/// A database a newer release has migrated is accepted, with nothing to
/// apply, when that release says this one may still use it
/// ([`OLDEST_READER`]); otherwise it is refused.
pub async fn migrate_in(tx: &Transaction<'_>) -> Result<(), Error> {
    tx.batch_execute("SELECT pg_advisory_xact_lock(hashtext('agent-lore migrate'))")
        .await?;
    tx.batch_execute(PREAMBLE).await?;
    let current = installed(tx).await?;
    readable(current, oldest(tx, current).await?)?;
    for version in (current + 1)..=SCHEMA_VERSION {
        tx.batch_execute(MIGRATIONS[(version - 1) as usize]).await?;
        tx.execute(
            "INSERT INTO agent_lore.schema_version (version) VALUES ($1)",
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
const READERS_SQL: &str = "INSERT INTO agent_lore.schema_readers (oldest) VALUES ($1)
     ON CONFLICT (only_row) DO UPDATE SET oldest = greatest(agent_lore.schema_readers.oldest, EXCLUDED.oldest)";

/// The version installed, 0 when none is.
async fn installed<C: GenericClient>(c: &C) -> Result<i32, Error> {
    let row = c
        .query_one(
            "SELECT coalesce(max(version), 0) FROM agent_lore.schema_version",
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
        .query_opt("SELECT oldest FROM agent_lore.schema_readers", &[])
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
            "the database is at version {current}, from a newer release of agent-lore that this one ({SCHEMA_VERSION}) cannot run on; upgrade agent-lore"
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
        sql.push_str(&format!("\n-- agent-lore schema version {}\n", i + 1));
        sql.push_str(migration);
        sql.push_str(&format!(
            "INSERT INTO agent_lore.schema_version (version) VALUES ({});\n",
            i + 1
        ));
    }
    sql.push_str(&format!(
        "INSERT INTO agent_lore.schema_readers (oldest) VALUES ({OLDEST_READER})
     ON CONFLICT (only_row) DO UPDATE SET oldest = greatest(agent_lore.schema_readers.oldest, EXCLUDED.oldest);\n"
    ));
    sql
}

/// The statements that let `role`, the role your application runs as, read,
/// write and change records, and read and write the pack log. It may not
/// delete records, nor change the log: forgetting removes a record's text
/// and keeps the row, so the log can still say a record existed. Run them as
/// the owning role after every [`migrate`] that changed the schema.
pub fn grant_sql(role: &str) -> String {
    let role = quote_ident(role);
    format!(
        "GRANT USAGE ON SCHEMA agent_lore TO {role};
         GRANT SELECT ON agent_lore.schema_version, agent_lore.schema_readers TO {role};
         GRANT SELECT, INSERT, UPDATE ON agent_lore.records, agent_lore.versions TO {role};
         GRANT SELECT, INSERT ON agent_lore.packs, agent_lore.pack_records TO {role};
         GRANT USAGE, SELECT ON ALL SEQUENCES IN SCHEMA agent_lore TO {role};"
    )
}

/// Quotes an identifier for SQL, doubling any quote inside it.
fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grant_quotes_the_role() {
        assert!(grant_sql("app\"; DROP").contains("\"app\"\"; DROP\""));
    }

    #[test]
    fn migration_sql_records_each_version() {
        let sql = migration_sql();
        assert!(sql.contains("CREATE SCHEMA IF NOT EXISTS agent_lore"));
        assert!(sql.contains("VALUES (1);"));
        assert!(sql.contains("VALUES (2);"));
    }
}
