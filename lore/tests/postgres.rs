//! The first version's promises (RFC 0001), on Postgres, and what only
//! Postgres adds: row-level security and the application's transactions.

mod common;

use agent_lore::{Kind, Lore, PackRequest, PgStore, PgTx, Scope, Trust, Write};

use common::{TestDb, behaviour};

async fn lore() -> Lore<PgStore> {
    let db = TestDb::new().await;
    Lore::new(PgStore::new(db.pool()))
}

#[tokio::test]
async fn keeps_when_a_record_was_written() {
    behaviour::keeps_when_a_record_was_written(&lore().await).await;
}

#[tokio::test]
async fn remembers_and_gets() {
    behaviour::remembers_and_gets(&lore().await).await;
}

#[tokio::test]
async fn duplicates_are_found() {
    behaviour::duplicates_are_found(&lore().await).await;
}

#[tokio::test]
async fn refuses_bad_input() {
    behaviour::refuses_bad_input(&lore().await).await;
}

#[tokio::test]
async fn recalls_by_search() {
    behaviour::recalls_by_search(&lore().await).await;
}

#[tokio::test]
async fn scopes_are_isolated() {
    behaviour::scopes_are_isolated(&lore().await).await;
}

#[tokio::test]
async fn replaces_older_records() {
    behaviour::replaces_older_records(&lore().await).await;
}

#[tokio::test]
async fn revisions_keep_versions() {
    behaviour::revisions_keep_versions(&lore().await).await;
}

#[tokio::test]
async fn forgetting_a_scope_leaves_no_text_in_it() {
    behaviour::forgetting_a_scope_leaves_no_text_in_it(&lore().await).await;
}

#[tokio::test]
async fn forgetting_removes_text() {
    behaviour::forgetting_removes_text(&lore().await).await;
}

#[tokio::test]
async fn lists_filter_and_page() {
    behaviour::lists_filter_and_page(&lore().await).await;
}

#[tokio::test]
async fn packs_thread_then_relevant() {
    behaviour::packs_thread_then_relevant(&lore().await).await;
}

#[tokio::test]
async fn packs_keep_to_budget() {
    behaviour::packs_keep_to_budget(&lore().await).await;
}

#[tokio::test]
async fn pack_logs_survive_changes() {
    behaviour::pack_logs_survive_changes(&lore().await).await;
}

#[tokio::test]
async fn packs_respect_scopes() {
    behaviour::packs_respect_scopes(&lore().await).await;
}

#[tokio::test]
async fn tidies_a_scope() {
    behaviour::tidies_a_scope(&lore().await).await;
}

#[tokio::test]
async fn relabels_a_record() {
    behaviour::relabels_a_record(&lore().await).await;
}

#[tokio::test]
async fn find_counts_nothing() {
    behaviour::find_counts_nothing(&lore().await).await;
}

#[tokio::test]
async fn promotes_into_a_wider_scope() {
    behaviour::promotes_into_a_wider_scope(&lore().await).await;
}

#[tokio::test]
async fn finds_similar_records() {
    behaviour::finds_similar_records(&lore().await).await;
}

fn trusted(text: &str) -> Write {
    Write {
        trust: Trust::Trusted,
        ..Write::new(Kind::Lesson, text)
    }
}

/// A query that forgets to name its scopes still sees only the scopes the
/// transaction was given, and none at all when it was given none.
#[tokio::test]
async fn row_level_security_is_the_second_lock() {
    let db = TestDb::new().await;
    let lore = Lore::new(PgStore::new(db.pool()));
    let a = Scope::new("agent:researcher").unwrap();
    let b = Scope::new("agent:writer").unwrap();
    lore.remember(&a, trusted("Lesson for a.")).await.unwrap();
    lore.remember(&b, trusted("Lesson for b.")).await.unwrap();

    let mut app = db.app().await;
    let count = "SELECT count(*) FROM agent_lore.records";
    let seen: i64 = app.query_one(count, &[]).await.unwrap().get(0);
    assert_eq!(seen, 0, "no scopes set: nothing visible");

    let tx = app.transaction().await.unwrap();
    tx.execute(
        "SELECT set_config('agent_lore.scopes', 'agent:writer', true)",
        &[],
    )
    .await
    .unwrap();
    let texts: Vec<String> = tx
        .query("SELECT text FROM agent_lore.records", &[])
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    assert_eq!(texts, vec!["Lesson for b."]);
    let versions: i64 = tx
        .query_one("SELECT count(*) FROM agent_lore.versions", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(versions, 1);
    // Writing into a scope the transaction was not given is refused.
    let sneak = tx
        .execute(
            "INSERT INTO agent_lore.records (scope, kind, trust, text, norm)
             VALUES ('agent:researcher', 'fact', 'trusted', 'planted', 'planted')",
            &[],
        )
        .await;
    assert!(sneak.is_err(), "a write outside the scopes was accepted");
    drop(tx);

    // The setting ends with its transaction.
    let seen: i64 = app.query_one(count, &[]).await.unwrap().get(0);
    assert_eq!(seen, 0);
}

/// The application's role may not delete records: forgetting keeps the row.
#[tokio::test]
async fn the_application_cannot_delete() {
    let db = TestDb::new().await;
    let app = db.app().await;
    let err = app
        .execute("DELETE FROM agent_lore.records", &[])
        .await
        .unwrap_err();
    assert_eq!(
        err.code(),
        Some(&tokio_postgres::error::SqlState::INSUFFICIENT_PRIVILEGE),
        "{err:?}"
    );
}

/// In the application's transaction, a record is kept if and only if the
/// transaction commits.
#[tokio::test]
async fn writes_join_the_applications_transaction() {
    let db = TestDb::new().await;
    let me = Scope::new("agent:researcher").unwrap();
    let mut app = db.app().await;

    let tx = app.transaction().await.unwrap();
    let lore = Lore::new(PgTx::new(&tx));
    lore.remember(&me, trusted("Rolled back with its run."))
        .await
        .unwrap();
    tx.rollback().await.unwrap();

    let tx = app.transaction().await.unwrap();
    let lore = Lore::new(PgTx::new(&tx));
    lore.remember(&me, trusted("Committed with its run."))
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let lore = Lore::new(PgStore::new(db.pool()));
    let texts: Vec<String> = lore
        .list(&[me], &Default::default())
        .await
        .unwrap()
        .into_iter()
        .map(|r| r.text)
        .collect();
    assert_eq!(texts, vec!["Committed with its run."]);
}

/// The owner reads every row with row-level security off, as `pg_dump`
/// does, so the tables can be backed up by the role that owns them
/// (ADR 0005); the application's role still sees nothing unscoped.
#[tokio::test]
async fn the_owner_can_back_up_every_scope() {
    let db = TestDb::new().await;
    let lore = Lore::new(PgStore::new(db.pool()));
    let a = Scope::new("agent:researcher").unwrap();
    let b = Scope::new("agent:writer").unwrap();
    lore.remember(&a, trusted("Lesson for a.")).await.unwrap();
    lore.remember(&b, trusted("Lesson for b.")).await.unwrap();
    lore.pack(
        std::slice::from_ref(&a),
        &PackRequest {
            run: Some("run-1".to_string()),
            ..PackRequest::new("lesson")
        },
    )
    .await
    .unwrap();

    let owner = common::connect(&db.owner_url).await;
    owner.batch_execute("SET row_security = off").await.unwrap();
    for (table, rows) in [
        ("records", 2),
        ("versions", 2),
        ("packs", 1),
        ("pack_records", 1),
    ] {
        let seen: i64 = owner
            .query_one(&format!("SELECT count(*) FROM agent_lore.{table}"), &[])
            .await
            .unwrap()
            .get(0);
        assert_eq!(seen, rows, "{table}");
    }
    let app = db.app().await;
    let seen: i64 = app
        .query_one("SELECT count(*) FROM agent_lore.records", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(seen, 0);
}

/// Migrating again changes nothing; the schema is at the expected version.
#[tokio::test]
async fn migrate_is_idempotent() {
    let db = TestDb::new().await;
    let mut owner = common::connect(&db.owner_url).await;
    agent_lore::migrate(&mut owner).await.unwrap();
    let version: i32 = owner
        .query_one("SELECT max(version) FROM agent_lore.schema_version", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(version, agent_lore::SCHEMA_VERSION);
}

/// A release migrates a schema a newer release left, with nothing to do,
/// as long as that release says it may.
#[tokio::test]
async fn an_older_release_accepts_a_newer_schema_only_when_allowed() {
    let db = TestDb::new().await;
    let mut owner = common::connect(&db.owner_url).await;
    owner
        .batch_execute("INSERT INTO agent_lore.schema_version (version) VALUES (99)")
        .await
        .unwrap();
    agent_lore::migrate(&mut owner).await.unwrap();

    owner
        .batch_execute("UPDATE agent_lore.schema_readers SET oldest = 99")
        .await
        .unwrap();
    let err = agent_lore::migrate(&mut owner).await.unwrap_err();
    assert!(err.to_string().contains("upgrade agent-lore"), "{err}");
}

/// Applied in the caller's transaction, the schema goes when it rolls back.
#[tokio::test]
async fn migrate_in_is_undone_with_the_callers_transaction() {
    let db = TestDb::empty().await;
    let mut owner = common::connect(&db.owner_url).await;
    let tx = owner.transaction().await.unwrap();
    agent_lore::migrate_in(&tx).await.unwrap();
    tx.rollback().await.unwrap();
    let left: i64 = owner
        .query_one(
            "SELECT count(*) FROM pg_namespace WHERE nspname = 'agent_lore'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 0);
}

/// The plain SQL script installs the same schema on an empty database.
#[tokio::test]
async fn migration_sql_installs_the_schema() {
    let db = TestDb::empty().await;
    let owner = common::connect(&db.owner_url).await;
    owner
        .batch_execute(&agent_lore::migration_sql())
        .await
        .unwrap();
    owner
        .batch_execute(&agent_lore::grant_sql(common::APP))
        .await
        .unwrap();
    let lore = Lore::new(PgStore::new(db.pool()));
    let me = Scope::new("agent:researcher").unwrap();
    assert!(
        lore.remember(&me, trusted("Installed by script."))
            .await
            .unwrap()
            .created
    );
}
