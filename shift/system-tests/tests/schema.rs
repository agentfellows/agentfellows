//! Installing the schema, and what the runtime role may do with it.

mod common;

use agent_shift::{AllowAll, Config, Executor, Outcome, Runtime, Shift};
use common::{RUNTIME, TestDb, connect, count};

struct Nothing;

impl Executor for Nothing {
    async fn run(&self, _: Shift) -> Result<Outcome, String> {
        Ok(Outcome::Done(serde_json::Value::Null))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_runtime_role_uses_the_tables_but_cannot_change_them() {
    let db = TestDb::new().await;
    let c = db.runtime().await;
    for ok in [
        "INSERT INTO agent_shift.agents (id) VALUES ('a')",
        "INSERT INTO agent_shift.wakes (agent, source) VALUES ('a', 'test')",
        "UPDATE agent_shift.agents SET paused = true WHERE id = 'a'",
        "SELECT count(*) FROM agent_shift.schema_version",
    ] {
        c.batch_execute(ok)
            .await
            .unwrap_or_else(|e| panic!("{ok}: {e}"));
    }
    for refused in [
        "CREATE TABLE agent_shift.sneaky (id int)",
        "ALTER TABLE agent_shift.wakes ADD COLUMN x int",
        "DROP TABLE agent_shift.wakes",
        "CREATE SCHEMA sneaky",
    ] {
        let err = c.batch_execute(refused).await.expect_err(refused);
        assert_eq!(
            err.code(),
            Some(&tokio_postgres::error::SqlState::INSUFFICIENT_PRIVILEGE),
            "{refused}: {err}"
        );
    }
    db.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn migrate_is_safe_to_run_again() {
    let db = TestDb::new().await;
    let mut owner = connect(&db.owner_url).await;
    agent_shift::migrate(&mut owner).await.unwrap();
    assert_eq!(
        count(&owner, "SELECT count(*) FROM agent_shift.schema_version").await,
        agent_shift::SCHEMA_VERSION as i64
    );
    db.drop().await;
}

/// Every column and index in agent-shift's schema, as text, to compare two
/// databases.
async fn describe(c: &tokio_postgres::Client) -> Vec<String> {
    c.query(
        "SELECT table_name || '.' || column_name || ' ' || data_type || ' ' || is_nullable
         FROM information_schema.columns WHERE table_schema = 'agent_shift'
         UNION ALL
         SELECT indexdef FROM pg_indexes WHERE schemaname = 'agent_shift'
         ORDER BY 1",
        &[],
    )
    .await
    .unwrap()
    .iter()
    .map(|r| r.get(0))
    .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn migration_sql_builds_the_same_schema_as_migrate() {
    let migrated = TestDb::new().await;
    let scripted = TestDb::empty().await;
    let owner = connect(&scripted.owner_url).await;
    owner
        .batch_execute(&agent_shift::migration_sql())
        .await
        .unwrap();
    let a = describe(&connect(&migrated.owner_url).await).await;
    let b = describe(&owner).await;
    assert!(a.len() > 20, "only {} columns and indexes", a.len());
    assert_eq!(a, b);
    // migrate on a scripted database finds nothing to do.
    let mut owner = connect(&scripted.owner_url).await;
    agent_shift::migrate(&mut owner).await.unwrap();
    migrated.drop().await;
    scripted.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_runtime_says_what_to_run_when_the_schema_is_not_ready() {
    let db = TestDb::empty().await;
    let err = Runtime::new(Config::new(&db.runtime_url), AllowAll, Nothing)
        .await
        .err()
        .expect("an empty database");
    assert!(err.to_string().contains("migrate"), "{err}");

    // Installed, but not granted.
    let mut owner = connect(&db.owner_url).await;
    agent_shift::migrate(&mut owner).await.unwrap();
    let err = Runtime::new(Config::new(&db.runtime_url), AllowAll, Nothing)
        .await
        .err()
        .expect("not granted");
    assert!(err.to_string().contains("grant_sql"), "{err}");

    // Granted: it starts.
    owner
        .batch_execute(&agent_shift::grant_sql(RUNTIME))
        .await
        .unwrap();
    Runtime::new(Config::new(&db.runtime_url), AllowAll, Nothing)
        .await
        .expect("ready");

    // A newer release that only added: this one still starts, and its
    // migrate has nothing to do.
    owner
        .batch_execute("INSERT INTO agent_shift.schema_version (version) VALUES (99)")
        .await
        .unwrap();
    Runtime::new(Config::new(&db.runtime_url), AllowAll, Nothing)
        .await
        .expect("a newer schema this release may use");
    agent_shift::migrate(&mut owner).await.unwrap();
    assert_eq!(
        count(
            &owner,
            "SELECT max(version)::bigint FROM agent_shift.schema_version"
        )
        .await,
        99
    );

    // A newer release that took something away says so, and this one stops.
    owner
        .batch_execute("UPDATE agent_shift.schema_readers SET oldest = 99")
        .await
        .unwrap();
    let err = Runtime::new(Config::new(&db.runtime_url), AllowAll, Nothing)
        .await
        .err()
        .expect("newer");
    assert!(err.to_string().contains("upgrade agent-shift"), "{err}");
    let err = agent_shift::migrate(&mut owner)
        .await
        .expect_err("migrate over a newer schema");
    assert!(err.to_string().contains("newer"), "{err}");
    db.drop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn migrate_in_is_undone_with_the_callers_transaction() {
    let db = TestDb::empty().await;
    let mut owner = connect(&db.owner_url).await;
    let tx = owner.transaction().await.unwrap();
    agent_shift::migrate_in(&tx).await.unwrap();
    tx.batch_execute("CREATE TABLE app_things (id int)")
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert_eq!(
        count(
            &owner,
            "SELECT count(*) FROM pg_tables WHERE tablename IN ('schema_version', 'app_things')"
        )
        .await,
        0
    );

    let tx = owner.transaction().await.unwrap();
    agent_shift::migrate_in(&tx).await.unwrap();
    tx.commit().await.unwrap();
    assert_eq!(
        count(
            &owner,
            "SELECT oldest::bigint FROM agent_shift.schema_readers"
        )
        .await,
        agent_shift::OLDEST_READER as i64
    );
    db.drop().await;
}

#[test]
fn grant_sql_quotes_the_role() {
    let sql = agent_shift::grant_sql("app\"; DROP TABLE x; --");
    assert!(sql.contains("\"app\"\"; DROP TABLE x; --\""), "{sql}");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tables_refuse_bad_rows() {
    let db = TestDb::new().await;
    let c = db.runtime().await;
    c.batch_execute("INSERT INTO agent_shift.agents (id) VALUES ('a'), ('b')")
        .await
        .unwrap();
    for (what, sql) in [
        (
            "a wake for an unknown agent",
            "INSERT INTO agent_shift.wakes (agent, source) VALUES ('nobody', 'x')",
        ),
        (
            "an unknown shift status",
            "INSERT INTO agent_shift.shifts (id, agent, status) VALUES ('s', 'a', 'sleeping')",
        ),
        (
            "an unknown gate decision",
            "INSERT INTO agent_shift.shifts (id, agent, status, gate_decision) VALUES ('s', 'a', 'done', 'maybe')",
        ),
        (
            "a repeated key for one agent",
            "INSERT INTO agent_shift.wakes (agent, source, dedup_key) VALUES ('a', 'x', 'k'), ('a', 'x', 'k')",
        ),
        (
            "two running shifts for one agent",
            "INSERT INTO agent_shift.shifts (id, agent, status) VALUES ('s1', 'a', 'running'), ('s2', 'a', 'running')",
        ),
    ] {
        assert!(c.batch_execute(sql).await.is_err(), "{what} was accepted");
    }
    // The same key for two agents is fine.
    c.batch_execute("INSERT INTO agent_shift.wakes (agent, source, dedup_key) VALUES ('a', 'x', 'k'), ('b', 'x', 'k')")
        .await
        .unwrap();
    db.drop().await;
}
