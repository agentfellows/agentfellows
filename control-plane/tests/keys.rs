//! The server's own schema, projects and API keys: installed by the rules
//! of ADR 0001, keys shown once and kept only as hashes, scopes checked,
//! revoking at once, every change in the project's audit chain.

mod common;

use agentfellows_control_plane::audit::{self, Actor};
use agentfellows_control_plane::keys::Store;
use agentfellows_control_plane::{Error, schema};
use common::{connect, fresh_runtime_db, pool, server_url};

fn scopes(s: &[&str]) -> Vec<String> {
    s.iter().map(|s| s.to_string()).collect()
}

#[tokio::test]
async fn a_key_is_shown_once_and_kept_only_as_a_hash() {
    let url = fresh_runtime_db().await;
    let store = Store::new(pool(&url));
    let owner = Actor::owner();
    let project = store
        .create_project(&owner, " Marketing desk ")
        .await
        .unwrap();
    assert_eq!(project.name, "Marketing desk");
    assert_eq!(store.projects().await.unwrap(), vec![project.clone()]);

    let made = store
        .create_key(
            &owner,
            &project.id,
            "demo app",
            &scopes(&["project:read", "audit:read"]),
        )
        .await
        .unwrap();
    assert!(made.secret.starts_with("af_") && made.secret.len() == 3 + 64);
    assert!(made.secret.starts_with(&made.key.prefix));

    let found = store.verify(&made.secret).await.unwrap().unwrap();
    assert_eq!(found.id, made.key.id);
    assert!(found.allows("audit:read") && !found.allows("keys:write"));
    assert_eq!(store.verify("af_not-a-key").await.unwrap(), None);
    assert_eq!(store.verify("sk-other").await.unwrap(), None);

    // The secret is nowhere in the database.
    let c = connect(&url).await;
    let tail: &str = &made.secret[3..];
    let rows = c
        .query(
            "SELECT count(*) FROM api_keys WHERE position($1 in prefix || encode(hash, 'hex')) > 0",
            &[&tail],
        )
        .await
        .unwrap();
    assert_eq!(rows[0].get::<_, i64>(0), 0);

    let revoked = store
        .revoke(&owner, &project.id, &made.key.id)
        .await
        .unwrap();
    assert!(revoked.revoked_at.is_some());
    assert_eq!(
        store.verify(&made.secret).await.unwrap(),
        None,
        "revoked at once"
    );
    store
        .revoke(&owner, &project.id, &made.key.id)
        .await
        .unwrap();

    let actions: Vec<String> = audit::list(&c, &project.id, 0, 10)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert_eq!(
        actions,
        [
            "key.revoked",
            "key.revoked",
            "key.created",
            "project.created"
        ]
    );
    assert!(audit::verify(&c, &project.id).await.unwrap().ok);
}

#[tokio::test]
async fn a_key_needs_known_scopes_and_its_own_name() {
    let url = fresh_runtime_db().await;
    let store = Store::new(pool(&url));
    let owner = Actor::owner();
    let project = store.create_project(&owner, "Desk").await.unwrap();
    for (name, s) in [
        ("a", scopes(&[])),
        ("b", scopes(&["runs:everything"])),
        (" ", scopes(&["project:read"])),
    ] {
        let err = store
            .create_key(&owner, &project.id, name, &s)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "{err}");
    }
    store
        .create_key(&owner, &project.id, "demo", &scopes(&["project:read"]))
        .await
        .unwrap();
    let again = store
        .create_key(&owner, &project.id, "Demo", &scopes(&["project:read"]))
        .await
        .unwrap_err();
    assert!(matches!(again, Error::Exists(_)), "{again}");
    let elsewhere = store
        .create_key(
            &owner,
            "0196f6a2-0000-7000-8000-0000000000ff",
            "x",
            &scopes(&["project:read"]),
        )
        .await
        .unwrap_err();
    assert!(matches!(elsewhere, Error::NotFound(_)), "{elsewhere}");
    assert_eq!(store.keys(&project.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_schema_follows_adr_0001() {
    // Migrating again changes nothing.
    let url = fresh_runtime_db().await;
    let base = url.split('?').next().unwrap().to_string();
    let mut owner = connect(&base).await;
    schema::migrate(&mut owner).await.unwrap();
    let version: i32 = owner
        .query_one("SELECT max(version) FROM agent_runtime.schema_version", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(version, schema::SCHEMA_VERSION);

    // A newer schema that allows this release is accepted; one that does
    // not is refused.
    owner
        .batch_execute("INSERT INTO agent_runtime.schema_version (version) VALUES (99)")
        .await
        .unwrap();
    schema::migrate(&mut owner).await.unwrap();
    owner
        .batch_execute("UPDATE agent_runtime.schema_readers SET oldest = 99")
        .await
        .unwrap();
    let err = schema::migrate(&mut owner).await.unwrap_err();
    assert!(err.to_string().contains("upgrade the server"), "{err}");

    // In the caller's transaction, it goes when that rolls back.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = format!("control_plane_rb_{}_{nanos}", std::process::id());
    let server = server_url();
    connect(&server)
        .await
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let mut c = connect(&format!("{}/{name}", server.rsplit_once('/').unwrap().0)).await;
    let tx = c.transaction().await.unwrap();
    schema::migrate_in(&tx).await.unwrap();
    tx.rollback().await.unwrap();
    let left: i64 = c
        .query_one(
            "SELECT count(*) FROM pg_namespace WHERE nspname = 'agent_runtime'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(left, 0);
}

#[tokio::test]
async fn the_server_role_cannot_rewrite_history_or_delete_keys() {
    let url = fresh_runtime_db().await;
    let base = url.split('?').next().unwrap().to_string();
    let owner = connect(&base).await;
    let role = format!("rt_app_{}", std::process::id());
    owner
        .batch_execute(&format!(
            "DO $$ BEGIN IF NOT EXISTS (SELECT 1 FROM pg_roles WHERE rolname = '{role}') THEN
                 CREATE ROLE {role} LOGIN PASSWORD 'app'; END IF; END $$;
             {}",
            schema::grant_sql(&role)
        ))
        .await
        .unwrap();
    let store = Store::new(pool(&url));
    let project = store.create_project(&Actor::owner(), "Desk").await.unwrap();

    let app_url = url.replacen("postgres:postgres@", &format!("{role}:app@"), 1);
    let app = connect(&app_url).await;
    for sql in [
        "DELETE FROM api_keys",
        "UPDATE audit_events SET action = 'x'",
        "DELETE FROM projects",
        "UPDATE api_keys SET scopes = '{keys:write}'",
    ] {
        let err = app.batch_execute(sql).await.expect_err(sql);
        assert_eq!(
            err.code(),
            Some(&tokio_postgres::error::SqlState::INSUFFICIENT_PRIVILEGE),
            "{sql}: {err}"
        );
    }
    // What it may do, it can.
    Store::new(pool(&app_url))
        .create_key(
            &Actor::owner(),
            &project.id,
            "demo",
            &scopes(&["project:read"]),
        )
        .await
        .unwrap();
}
