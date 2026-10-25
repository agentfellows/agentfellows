//! The server's own schema, projects and API keys: installed by the rules
//! of ADR 0001, keys shown once and kept only as hashes, scopes checked,
//! revoking at once, every change in the project's audit chain, and each
//! change inside the caller's transaction.

mod common;

use agentfellows_control_plane::audit::{self, Actor};
use agentfellows_control_plane::keys;
use agentfellows_control_plane::{Error, schema};
use common::{connect, fresh_runtime_db, server_url};

fn scopes(s: &[&str]) -> Vec<String> {
    s.iter().map(|s| s.to_string()).collect()
}

#[tokio::test]
async fn a_key_is_shown_once_and_kept_only_as_a_hash() {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let owner = Actor::owner();
    let tx = c.transaction().await.unwrap();
    let project = keys::create_project(&tx, &owner, " Marketing desk ")
        .await
        .unwrap();
    let made = keys::create_key(
        &tx,
        &owner,
        &project.id,
        "demo app",
        &scopes(&["project:read", "audit:read"]),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(project.name, "Marketing desk");
    assert_eq!(keys::projects(&c).await.unwrap(), vec![project.clone()]);
    assert!(made.secret.starts_with("af_") && made.secret.len() == 3 + 64);
    assert!(made.secret.starts_with(&made.key.prefix));
    assert!(
        !format!("{made:?}").contains(&made.secret),
        "debug output hides it"
    );

    let found = keys::verify(&c, &made.secret).await.unwrap().unwrap();
    assert_eq!(found.id, made.key.id);
    assert!(found.allows("audit:read") && !found.allows("keys:write"));
    assert_eq!(keys::verify(&c, "af_not-a-key").await.unwrap(), None);
    assert_eq!(keys::verify(&c, "sk-other").await.unwrap(), None);

    // The secret is nowhere in the database.
    let tail: &str = &made.secret[3..];
    let rows = c
        .query(
            "SELECT count(*) FROM agent_runtime.api_keys WHERE position($1 in prefix || encode(hash, 'hex')) > 0",
            &[&tail],
        )
        .await
        .unwrap();
    assert_eq!(rows[0].get::<_, i64>(0), 0);

    for _ in 0..2 {
        let tx = c.transaction().await.unwrap();
        let revoked = keys::revoke(&tx, &owner, &project.id, &made.key.id)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        assert!(revoked.revoked_at.is_some());
    }
    assert_eq!(
        keys::verify(&c, &made.secret).await.unwrap(),
        None,
        "revoked at once"
    );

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
async fn a_project_and_its_key_are_made_together_or_not_at_all() {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let tx = c.transaction().await.unwrap();
    keys::create_project(&tx, &Actor::owner(), "Desk")
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    assert!(keys::projects(&c).await.unwrap().is_empty());
    let events: i64 = c
        .query_one("SELECT count(*) FROM agent_runtime.audit_events", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(events, 0, "the audit event went with it");
}

#[tokio::test]
async fn a_key_needs_known_scopes_and_its_own_name() {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let owner = Actor::owner();
    let tx = c.transaction().await.unwrap();
    let project = keys::create_project(&tx, &owner, "Desk").await.unwrap();
    for (name, s) in [
        ("a", scopes(&[])),
        ("b", scopes(&["runs:everything"])),
        (" ", scopes(&["project:read"])),
    ] {
        let err = keys::create_key(&tx, &owner, &project.id, name, &s)
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "{err}");
    }
    keys::create_key(&tx, &owner, &project.id, "demo", &scopes(&["project:read"]))
        .await
        .unwrap();
    let again = keys::create_key(&tx, &owner, &project.id, "Demo", &scopes(&["project:read"]))
        .await
        .unwrap_err();
    assert!(matches!(again, Error::Exists(_)), "{again}");
    let elsewhere = keys::create_key(
        &tx,
        &owner,
        "0196f6a2-0000-7000-8000-0000000000ff",
        "x",
        &scopes(&["project:read"]),
    )
    .await
    .unwrap_err();
    assert!(matches!(elsewhere, Error::NotFound(_)), "{elsewhere}");
    // Each refusal left the transaction usable.
    tx.commit().await.unwrap();
    assert_eq!(keys::keys(&c, &project.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_wrong_search_path_is_refused() {
    let url = fresh_runtime_db().await;
    schema::check_search_path(&connect(&url).await)
        .await
        .unwrap();
    let base = url.split('?').next().unwrap().to_string();
    let plain = connect(&base).await;
    let err = schema::check_search_path(&plain).await.unwrap_err();
    assert!(
        err.to_string().contains("search_path=agent_runtime"),
        "{err}"
    );
    plain
        .batch_execute("CREATE TABLE public.audit_events (x int)")
        .await
        .unwrap();
    let err = schema::check_search_path(&plain).await.unwrap_err();
    assert!(
        err.to_string()
            .contains("audit_events is public.audit_events"),
        "{err}"
    );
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
    let mut c = connect(&url).await;
    let tx = c.transaction().await.unwrap();
    let project = keys::create_project(&tx, &Actor::owner(), "Desk")
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let app_url = url.replacen("postgres:postgres@", &format!("{role}:app@"), 1);
    let mut app = connect(&app_url).await;
    for sql in [
        "DELETE FROM agent_runtime.api_keys",
        "UPDATE agent_runtime.audit_events SET action = 'x'",
        "DELETE FROM agent_runtime.projects",
        "UPDATE agent_runtime.api_keys SET scopes = '{keys:write}'",
        "DELETE FROM agent_runtime.people",
        "DELETE FROM agent_runtime.passkeys",
        "UPDATE agent_runtime.passkeys SET person_id = gen_random_uuid()",
        "UPDATE agent_runtime.sessions SET expires_at = now() + interval '1 year'",
        "DELETE FROM agent_runtime.invites",
        "DELETE FROM agent_runtime.members",
        "DELETE FROM agent_runtime.grades",
        "DELETE FROM agent_runtime.agent_revisions",
        "UPDATE agent_runtime.agent_revisions SET settings = '{}'",
        "DELETE FROM agent_runtime.tools",
    ] {
        let err = app.batch_execute(sql).await.expect_err(sql);
        assert_eq!(
            err.code(),
            Some(&tokio_postgres::error::SqlState::INSUFFICIENT_PRIVILEGE),
            "{sql}: {err}"
        );
    }
    // What it may do, it can.
    let tx = app.transaction().await.unwrap();
    keys::create_key(
        &tx,
        &Actor::owner(),
        &project.id,
        "demo",
        &scopes(&["project:read"]),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

/// A key with every scope, `*`, carries those to come too; renewing a key
/// gives it every scope, keeps its name and revokes the old one.
#[tokio::test]
async fn every_scope_and_a_renewed_key() {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let owner = Actor::owner();
    let tx = c.transaction().await.unwrap();
    let project = keys::create_project(&tx, &owner, "Desk").await.unwrap();
    let root = keys::create_key(
        &tx,
        &owner,
        &project.id,
        "root",
        &scopes(&[keys::EVERY_SCOPE]),
    )
    .await
    .unwrap();
    assert!(root.key.allows("events:read"));
    assert!(root.key.allows("a:scope-the-server-gains-later"));
    let first = keys::create_key(
        &tx,
        &owner,
        &project.id,
        "first key",
        &scopes(&["runs:read"]),
    )
    .await
    .unwrap();
    assert!(!first.key.allows("events:read"));

    let renewed = keys::renew(&tx, &owner, &first.secret).await.unwrap();
    assert_eq!(renewed.key.name, "first key");
    assert!(renewed.key.allows("events:read"));
    assert!(
        keys::verify(&tx, &first.secret).await.unwrap().is_none(),
        "the old one is revoked"
    );
    assert!(keys::verify(&tx, &renewed.secret).await.unwrap().is_some());
    let again = keys::renew(&tx, &owner, &first.secret).await.unwrap_err();
    assert!(matches!(again, Error::NotFound(_)), "{again}");
    tx.commit().await.unwrap();
}
