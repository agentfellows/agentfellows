//! agent-post as a library in an application's Postgres database (RFC 0021
//! step 1, the repository's ADR 0001): its tables in their own schema,
//! installed in the application's migration transaction, the oldest
//! release that may read them recorded, and the application's own search
//! path left as it was. Runs with `AGENT_POST_TEST_POSTGRES` only.

mod common;

use agent_post::store::{self, Store};

async fn connect(url: &str) -> tokio_postgres::Client {
    let (client, connection) = tokio_postgres::connect(url, tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(connection);
    client
}

#[tokio::test(flavor = "multi_thread")]
async fn the_tables_live_in_their_own_schema_and_an_older_release_is_refused() {
    let Ok(admin) = std::env::var("AGENT_POST_TEST_POSTGRES") else {
        return;
    };
    let db = format!("ap_library_{}", std::process::id());
    let admin_client = connect(&admin).await;
    for sql in [
        format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)"),
        format!("CREATE DATABASE {db}"),
    ] {
        admin_client.batch_execute(&sql).await.unwrap();
    }
    let (head, _) = admin.rsplit_once('/').unwrap();
    let url = format!("{head}/{db}");
    let mut app = connect(&url).await;

    // The application's own table and migration, in the same transaction.
    let tx = app.transaction().await.unwrap();
    tx.batch_execute("CREATE TABLE app_things (id int)")
        .await
        .unwrap();
    store::migrate_in(&tx).await.unwrap();
    let path: String = tx
        .query_one("SELECT current_setting('search_path')", &[])
        .await
        .unwrap()
        .get(0);
    assert!(
        !path.contains("agent_post"),
        "search path left as it was: {path}"
    );
    tx.commit().await.unwrap();

    // Every table of agent-post's is in its schema; none in the
    // application's.
    let in_public: i64 = app
        .query_one(
            "SELECT count(*) FROM information_schema.tables
             WHERE table_schema = 'public' AND table_name <> 'app_things'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(in_public, 0);
    let row = app
        .query_one(
            "SELECT (SELECT max(version) FROM agent_post.schema_version),
                    (SELECT oldest FROM agent_post.schema_readers)",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(
        (row.get::<_, i64>(0), row.get::<_, i64>(1)),
        (store::SCHEMA_VERSION, store::OLDEST_READER)
    );

    // Again: nothing to do.
    let tx = app.transaction().await.unwrap();
    store::migrate_in(&tx).await.unwrap();
    tx.commit().await.unwrap();

    // The store opens there and works.
    let s = Store::open(&store::in_schema(&url)).await.unwrap();
    drop(s);

    // A newer release that this one may not read: refused, by migrate_in
    // and by opening the store.
    app.batch_execute("UPDATE agent_post.schema_readers SET oldest = 999")
        .await
        .unwrap();
    let tx = app.transaction().await.unwrap();
    let err = store::migrate_in(&tx).await.unwrap_err();
    assert!(err.to_string().contains("upgrade agent-post"), "{err}");
    drop(tx);
    let Err(err) = Store::open(&store::in_schema(&url)).await else {
        panic!("a newer schema was opened");
    };
    assert!(err.to_string().contains("upgrade agent-post"), "{err}");

    drop(app);
    admin_client
        .batch_execute(&format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)"))
        .await
        .unwrap();
}
