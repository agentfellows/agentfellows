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
    // What the server writes as a run starts, it may.
    app.batch_execute("UPDATE agent_runtime.runs SET prompt = prompt WHERE false")
        .await
        .expect("the server role writes a run's prompt");
    app.batch_execute("UPDATE agent_runtime.runs SET admitted = false, lane = lane WHERE false")
        .await
        .expect("the server role queues a run on its lane");
    // A removed connection takes its tools with it (RFC 0009), and a
    // connection's rows are its own.
    app.batch_execute(
        "DELETE FROM agent_runtime.tools WHERE false;
         DELETE FROM agent_runtime.connections WHERE false",
    )
    .await
    .expect("the server role removes a connection's tools and the connection");
    // A profile changes in place (PUT /v1/profiles/{id}), as when a
    // project's providers move to one agent-workspace service.
    app.batch_execute(
        "UPDATE agent_runtime.provider_profiles
         SET name = name, kind = kind, service_url = service_url, key_env = key_env, upstream = upstream
         WHERE false",
    )
    .await
    .expect("the server role changes a provider profile");
    // A connection's upkeep (RFC 0016): a sign-in lapses and is signed in
    // again, a person sets its limits, a limit reached is told of once.
    let p = &project.id;
    app.batch_execute(&format!(
        "INSERT INTO agent_runtime.sign_ins_lapsed (project_id, connection, why)
             VALUES ('{p}', 'drive', 'expired') ON CONFLICT DO NOTHING;
         DELETE FROM agent_runtime.sign_ins_lapsed WHERE project_id = '{p}';
         INSERT INTO agent_runtime.connection_limits (project_id, connection, per_run, per_day)
             VALUES ('{p}', 'drive', 5, 50);
         INSERT INTO agent_runtime.connection_limits (project_id, connection, per_run, per_day)
             VALUES ('{p}', 'drive', 6, 60) ON CONFLICT (project_id, connection)
             DO UPDATE SET per_run = 6, per_day = 60, set_at = now();
         INSERT INTO agent_runtime.connection_limits_told (key)
             VALUES ('drive:run') ON CONFLICT DO NOTHING"
    ))
    .await
    .expect("the server role keeps a connection's upkeep");
    // Briefs (RFC 0025): opened, locked, moved on, pieces handed out and
    // in, entries added, as the server does with its role.
    app.batch_execute(&format!(
        "BEGIN;
         INSERT INTO agent_runtime.briefs (id, project_id, title, request, lead_id, budget_usd,
             max_runs, opened_by_kind, opened_by_id)
             VALUES ('0196f6a2-0000-7000-8000-0000000000b1', '{p}', 'Launch', 'Plan it.',
                     gen_random_uuid(), 2, 12, 'person', 'p');
         SELECT 1 FROM agent_runtime.briefs FOR UPDATE;
         UPDATE agent_runtime.briefs SET state = 'working', stopped_reason = '', updated_at = now();
         INSERT INTO agent_runtime.brief_pieces (brief_id, number, title, assignee_id)
             VALUES ('0196f6a2-0000-7000-8000-0000000000b1', 1, 'Audience', gen_random_uuid());
         UPDATE agent_runtime.brief_pieces SET state = 'done', result = 'Founders', updated_at = now();
         INSERT INTO agent_runtime.brief_entries (brief_id, kind, by_kind, by_id, text)
             VALUES ('0196f6a2-0000-7000-8000-0000000000b1', 'request', 'person', 'p', 'Plan it.');
         COMMIT;"
    ))
    .await
    .expect("the server role keeps briefs");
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
        "UPDATE agent_runtime.agent_revisions SET settings = '{}'",
        "UPDATE agent_runtime.provider_profiles SET company_id = gen_random_uuid()",
    ] {
        let err = app.batch_execute(sql).await.expect_err(sql);
        assert_eq!(
            err.code(),
            Some(&tokio_postgres::error::SqlState::INSUFFICIENT_PRIVILEGE),
            "{sql}: {err}"
        );
    }
    // An agent's revisions go when it is deleted for good (RFC 0076), and
    // are otherwise never changed, as refused above.
    app.batch_execute("DELETE FROM agent_runtime.agent_revisions")
        .await
        .expect("the server role deletes an agent's settings");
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

#[tokio::test]
async fn a_database_past_a_version_gets_what_was_added_after() {
    // A database migrated before the shift hook's table existed: at
    // version 17, without it. Migrating makes it.
    let url = fresh_runtime_db().await;
    let base = url.split('?').next().unwrap().to_string();
    let mut owner = connect(&base).await;
    owner
        .batch_execute(
            "DROP TABLE agent_runtime.shift_hooks;
             DELETE FROM agent_runtime.schema_version WHERE version > 17;",
        )
        .await
        .unwrap();
    schema::migrate(&mut owner).await.unwrap();
    let found: Option<String> = owner
        .query_one("SELECT to_regclass('agent_runtime.shift_hooks')::text", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(found.as_deref(), Some("agent_runtime.shift_hooks"));
}

/// RFC 0065: version 62 gives keys holding `proposals:read` the scope
/// `approvals:read`, and escalations of kind `proposal`, and the rules
/// choosing their policy, the kind `approval`.
#[tokio::test]
async fn migrating_renames_proposals_to_approvals() {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let owner = Actor::owner();
    let tx = c.transaction().await.unwrap();
    let project = keys::create_project(&tx, &owner, "Desk").await.unwrap();
    let made = keys::create_key(
        &tx,
        &owner,
        &project.id,
        "reviewer",
        &scopes(&["runs:read", "approvals:read"]),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // The database as version 61 left it, with the old words.
    let base = url.split('?').next().unwrap().to_string();
    let mut db = connect(&base).await;
    db.batch_execute("DELETE FROM agent_runtime.schema_version WHERE version > 61;")
        .await
        .unwrap();
    db.execute(
        "UPDATE agent_runtime.api_keys SET scopes = ARRAY['runs:read', 'proposals:read']
         WHERE id = $1::text::uuid",
        &[&made.key.id],
    )
    .await
    .unwrap();
    db.execute(
        "INSERT INTO agent_runtime.escalations
             (project_id, kind, subject_kind, subject_id, title, reason, policy)
         VALUES ($1::text::uuid, 'proposal', 'proposal', 'p1', 'Waiting', 'A day', 'default')",
        &[&project.id],
    )
    .await
    .unwrap();
    let rules = serde_json::json!({
        "policies": [], "default": "default",
        "rules": [{ "kind": "errors", "policy": "a" }, { "kind": "proposal", "policy": "b" }],
    });
    db.execute(
        "INSERT INTO agent_runtime.escalation_settings (project_id, policies)
         VALUES ($1::text::uuid, $2)",
        &[&project.id, &rules],
    )
    .await
    .unwrap();

    schema::migrate(&mut db).await.unwrap();
    let key: Vec<String> = db
        .query_one(
            "SELECT scopes FROM agent_runtime.api_keys WHERE id = $1::text::uuid",
            &[&made.key.id],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(key, scopes(&["runs:read", "approvals:read"]));
    let row = db
        .query_one(
            "SELECT kind, subject_kind FROM agent_runtime.escalations",
            &[],
        )
        .await
        .unwrap();
    let (kind, subject): (String, String) = (row.get(0), row.get(1));
    assert_eq!((kind.as_str(), subject.as_str()), ("approval", "approval"));
    let policies: serde_json::Value = db
        .query_one(
            "SELECT policies FROM agent_runtime.escalation_settings",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(
        policies["rules"],
        serde_json::json!([{ "kind": "errors", "policy": "a" }, { "kind": "approval", "policy": "b" }])
    );
}

/// RFC 0065: version 63 gives keys holding `notices:write` the scope
/// `notifications:write`, and an event endpoint the new name of each
/// renamed action prefix, after the old one.
#[tokio::test]
async fn migrating_renames_notices_and_the_prefixes_of_an_event_endpoint() {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let owner = Actor::owner();
    let tx = c.transaction().await.unwrap();
    let project = keys::create_project(&tx, &owner, "Desk").await.unwrap();
    let made = keys::create_key(
        &tx,
        &owner,
        &project.id,
        "teller",
        &scopes(&["notifications:write"]),
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();

    // The database as version 62 left it, with the old words.
    let base = url.split('?').next().unwrap().to_string();
    let mut db = connect(&base).await;
    db.batch_execute("DELETE FROM agent_runtime.schema_version WHERE version > 62;")
        .await
        .unwrap();
    db.execute(
        "UPDATE agent_runtime.api_keys SET scopes = ARRAY['notices:write']
         WHERE id = $1::text::uuid",
        &[&made.key.id],
    )
    .await
    .unwrap();
    db.execute(
        "INSERT INTO agent_runtime.event_endpoints (project_id, url, actions)
         VALUES ($1::text::uuid, 'https://app.example/events',
                 ARRAY['agent.', 'run.error', 'proposal.', 'notice.sent', 'run.failed'])",
        &[&project.id],
    )
    .await
    .unwrap();

    schema::migrate(&mut db).await.unwrap();
    let key: Vec<String> = db
        .query_one(
            "SELECT scopes FROM agent_runtime.api_keys WHERE id = $1::text::uuid",
            &[&made.key.id],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(key, scopes(&["notifications:write"]));
    let actions: Vec<String> = db
        .query_one("SELECT actions FROM agent_runtime.event_endpoints", &[])
        .await
        .unwrap()
        .get(0);
    // `run.failed` was there already, so it is not added twice.
    assert_eq!(
        actions,
        scopes(&[
            "agent.",
            "run.error",
            "proposal.",
            "notice.sent",
            "run.failed",
            "approval.",
            "notification.sent",
        ])
    );
}

/// SHA-256 of each released migration, version 1 first. A database past a
/// version never runs it again, so a change to one reaches only new
/// databases; a change belongs in a new version, with its hash added here.
const RELEASED: &[&str] = &[
    "9886429910fcd043490a50e4aa6a01906be32c1ada9cb6e17fd59046f4858f22",
    "9619def07af6587f73f1fa2b8bdd2608a4bf4a45180e370abde2c5c76fd37be5",
    "6b80c429db381839f87ce4fef6ee5cd31785c11a9c9e2d41199e6edf1a9c67fb",
    "0df97ac107a4f7ae82159eaf1467caaa9e43e090f53f66d04011eb0767b9a1e3",
    "502decaffc3bbf7914386f712dcc015e3a15245cb5d73c8d522c9807e119d50e",
    "f357b53a2fa087a1fefebbeb66ec6f47cc6a0890f818748ff31f31fd6f9b01a9",
    "2d3de97aa418bf8cba1f95653fa48d7d549c53f32c07fb531b1ef9812c417b16",
    "9058342c4862bc7d5054f7961184462986b6b46d3beef7f6c815cb34880cce63",
    "2d11e6b839ac6948a2c9155bf2bd3d1e4de0e0af280abfaa6ce1e734e5f4bc64",
    "82d66f2bf7a3354f0e56be8619eed54c4fc4bea085a5a39855e00745ab23c439",
    "382345216df3923c3fd2e08e9d9933471c2a3681ee19ddf68413e95414cc785f",
    "171688ffae9a8f86769fe96edf8248930a716263958d2d530f13463f4e0185cb",
    "badf2968092f64db4b5b2b10e740fc24cfa1cb1cc459a1a847d01c891b8aed20",
    "92867a21d0edef8466f3bc794c3d65bb404a901190baa84ffc406470e4bb0687",
    "dbb90732e3c27a71e52c5fe04c570fe5a53759cb69e76970cf29bfb76219a718",
    "dfd113c044f3e36d6955facf227f242cd112ff2c388413db125d1832f8512814",
    "f85971aea3139a308c602726b7e0cc5797b8f352a7b7b1f62769b2ab04edd608",
    "10f87b25f276751ca414d0c42abf13c6eedfac6e0ba6797d7af0699252d15fa9",
    "ab1e4e82614f17e256c11027ea16aa8ba7839516351500e872d0efd75f20f26a",
    "271626406d0c01ce7ab0789d24769ccccdc27479d5491e6aa5b7f12228efd5dc",
    "005d73b52369c6224a07ba5a46083f166c3e877048c48e1b9e0c4c6f35c59975",
    "7a760c70ea2a6a5875f8f2898c9661cffc5f26726ea4ec4e6b7e22dcfb3b0bb9",
    "b95061499b589e7ffc93983fd2bd961e80bea7656da3ccbc8b12bc802041ffff",
    "f5e7a162264d8e8a3539e1a86b3925a31cfdfa4317f2dd4dd749afa69a6561fe",
    "8f986a95f7e92e9820a0abaccf4939e4f912cd6ee94ee94a9aa636f81448ac21",
    "f46861e3757482477210254c2c814e5505276db3de94b6e8d9a2ad9c47ad42f8",
    "706268b332b38c95de64e0f67d767ef858bede3756f983a9aa55e7d7ef63c73a",
    "f7106aa02a64d3f9d5ec10f016dca9e25228047e1cbfc21d0412fc1594c3875c",
    "4e582f5100fdf32bf09293453a6e611b004cc643922c080264dff543fbeb75ae",
    "4dbd1afaf9b575770516da0719217a4bd332e09fcc16b96bcbff27dc1a022654",
    "2597c2ed8f9f21e09688427e83b8d1461abbaf32e4628cdbb105d0cc02d4d10a",
    "1acf0a32988c64c00f5ece3e69bc37aac4dc684ca09e531ab915aa891b599408",
    "938f1a3c7a42df4b4b58e3511b1c7154562e83b66a6372b322e8ae7ec55ea83d",
    "f8fcfaf6f2e6920aeb3321043cde803c405a606af822bb90c76f8633929e5cf4",
    "3b41189157ffa471725b541074faf3f5f0ec5f2fcfd2a4f5da325859a3a8f2e3",
    "a38d5cbd66c8e050c4c3a22819738eedf9f1d34493ffbb3e5a7703d1f588d19d",
    "cbcde6308f810e4c8a91d2eab556363679100e136a608033a4c00532c54a8d43",
    "f0629fe16b89b00386fba80239f18f6d3ff78c02b36498caf4b80ee593da023b",
    "85ec86336452490f9e8202c5be38dd8b7e2a123c29a3ad8bdd25d8117a23a0d1",
    "c38703d187e4cef1a08d6794b701a8514b50beec2990b3815f71efff10c24beb",
    "486f5965c21555fcba40d8b9bb02224d089ddbd46bc1c4999d482d37e1a28a8e",
    "9838a7cd6409cf04a789b3f77b1d3c1e54fe3bd10e7919e8092227c8b21e0332",
    "7a7bc4a3ad66d1f9c68f6a9a6e08dbd764ec010c80d4954c247d919a392768b3",
    "98826242ac09787148da7fad4a7a16ae7219d904f76db48f3d9330b35e48e0f3",
    "c5afa3c054f1875978e3ba9997cc7f5e8d72e55cda40394e0e9c28504bea2e33",
    "6a3579f18466cd4206bbf73c19c0c36cd6a53a56e4192915cecd2e6a6c177bb9",
    "8c378301de71b75c7ac59d165e910a3f8556f3418b43009b7e50ee024f366644",
    "4d7c40cac67eefb3866a5f152dcdbb32ba4ce808356518f727661e3be6ce9425",
    "2e0b9cfacef065ec2f491226693f0f25e97fb756a2371ed2096a1319cd072bbe",
    "ed1cee6696dccad0b685f5cdf6a9a3027d1db0b9f99d54308e11ecece3f2aec9",
    "c9af83e0ba86ef956409b6fa287ab2571c948e7f058f590bdca725b1e58e42e7",
    "1fc63273af49aa916387b99f8a88ffe877816be0cb05448fad317ff53bba9de3",
    "b5b2e4fcea517ca68f2c5e11c2f553de7bb17d3519b43638ec0870a337f11c9b",
    "e6a6a6d071e84222ef4b7446ddd451d7e344a38476bed60f59eec65f637ee199",
    "a18770857a08cf75e0fa15f426f49d20a4c6946a83cbae4e3ed33d5284e737aa",
    "ec240839c3e3d9a10289dc8c4acc6275742034c8329dbcec5b570940e11959a5",
    "fa406c6758bedcdb220970232cc9397b015133c1f32c6766396cd5ffe6cc90a8",
    "a9b499e602876dcd5607b7d97994d02b94e804d04ab11fe4ecc080783bb5ec11",
    "c71d6893f3bb2342964846693ebfdc1088fe3ce2cdbe5d784cfd4baf2dfd1419",
    "37f8f19451d546a1be030051dbb33d5f304d1337eabdc4561089775cabbf313c",
    "31fdf50f3c7cbf672b611488fb746c1e3a9ac8f9d079a864fe00ef6548cf56b9",
    "4ee5c6d410a6296ccde8a073c675bb21df68b6d45e7fbcfb97506485e1d6ef39",
    "9e81ca6e7b24d739c474f35efe79e5ceeb086ea5a57e7bf7e026ea887932a137",
    "3a0ccb4c30bd0e45c6bac189f2a03327ee3f2d820117639fb08d48e8c02e772b",
    "af8450f98cf2f286466f4a1b459a9d6b360b6ea410063eac5453ec92b468e900",
    "f24d97e8b905e15ddd2ce326659dc5487154e2803452942a298d3424167a5bb4",
    "18730af4f6d04ffaaad946b4062f87fbba2666a74c2561f175f261e164f87539",
    "5cf6c6beed981c580e034e2b870137199bd489f9de8918d0207c20f7499deae7",
    "6b65e1f8e68424ac990ef42b6a3fb483e749c7a60907e2791cf7a748d826deac",
    "998b552610fe0fa1c092c835461ea57708260b92a2772fdbb3d09a71727b8af1",
    "f193a1b421b5cb11643ef764de0d2e74f91deb37d5614b30f1f13ea2c15bd9ba",
    "c64f0e48ad294cea73cf3754835b9ed05008bd5da28a00ab0c39cbfbf37bef50",
    "be6592732c461270e15346d64b88ea1a2e3ae72df3b511abbb73ab1b1afbf55b",
    "8722d59e09e38f845cf8a78cc0025876f31be32e10a9c9b66f660b5a2d2dc270",
];

#[test]
fn a_released_migration_never_changes() {
    use sha2::{Digest, Sha256};
    let hashes: Vec<String> = schema::MIGRATIONS
        .iter()
        .map(|m| {
            Sha256::digest(m.as_bytes())
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect()
        })
        .collect();
    for (i, released) in RELEASED.iter().enumerate() {
        assert_eq!(
            &hashes[i],
            released,
            "version {} changed after its release; add a new version instead",
            i + 1
        );
    }
    assert_eq!(
        hashes.len(),
        RELEASED.len(),
        "a new version: add its hash to RELEASED: {:?}",
        &hashes[RELEASED.len()..]
    );
}

/// Every column the server's code updates is granted to its role. A column
/// added later and written by an UPDATE fails only on an installed server,
/// as the tests run as the owner: V42's `admitted` and `lane` did, and every
/// run of a project with a shift hook was refused.
#[test]
fn every_column_the_server_updates_is_granted() {
    let grants = schema::grant_sql("app");
    // Table to the columns its role may update; None is every column.
    let mut granted: std::collections::HashMap<String, Option<Vec<String>>> =
        std::collections::HashMap::new();
    for statement in grants.split(';') {
        let statement = statement.split_whitespace().collect::<Vec<_>>().join(" ");
        let Some(rest) = statement.strip_prefix("GRANT ") else {
            continue;
        };
        let Some((privileges, on)) = rest.split_once(" ON ") else {
            continue;
        };
        let Some(at) = privileges.find("UPDATE") else {
            continue;
        };
        let after = privileges[at + "UPDATE".len()..].trim_start();
        let columns: Option<Vec<String>> = after.strip_prefix('(').map(|list| {
            list[..list.find(')').unwrap()]
                .split(',')
                .map(|c| c.trim().to_string())
                .collect()
        });
        let tables = on.split(" TO ").next().unwrap();
        for table in tables.split(',') {
            let table = table
                .trim()
                .trim_start_matches("agent_runtime.")
                .to_string();
            let entry = granted.entry(table).or_insert(Some(Vec::new()));
            match (entry.as_mut(), &columns) {
                (Some(have), Some(more)) => have.extend(more.iter().cloned()),
                _ => *entry = None,
            }
        }
    }

    let mut files = Vec::new();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut dirs = vec![root.join("src"), root.join("server").join("src")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
            } else if path.extension().is_some_and(|e| e == "rs")
                // Migrations run as the schema's owner, not the server's role.
                && !path.ends_with("src/schema.rs")
            {
                files.push(path);
            }
        }
    }
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut missing = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap().replace('\\', " ");
        for part in text.split("UPDATE agent_runtime.").skip(1) {
            let table: String = part.chars().take_while(|c| ident(*c)).collect();
            let statement = part.split('"').next().unwrap();
            let statement = statement.split_whitespace().collect::<Vec<_>>().join(" ");
            let Some((_, set)) = statement.split_once(" SET ") else {
                continue;
            };
            let set = [" WHERE ", " FROM ", " RETURNING "]
                .iter()
                .fold(set, |s, end| s.split(end).next().unwrap());
            for piece in set.split(',') {
                let piece = piece.trim();
                let column: String = piece.chars().take_while(|c| ident(*c)).collect();
                let written =
                    !column.is_empty() && piece[column.len()..].trim_start().starts_with('=');
                let allowed = match granted.get(&table) {
                    Some(None) => true,
                    Some(Some(columns)) => columns.contains(&column),
                    None => false,
                };
                if written && !allowed {
                    missing.push(format!("{table}.{column} ({})", file.display()));
                }
            }
        }
    }
    missing.sort();
    missing.dedup();
    assert!(
        missing.is_empty(),
        "updated but not granted to the server's role: {missing:?}"
    );
}

/// Every table a migration makes is written by the server as its role, so
/// each must be named in `grant_sql`, or the installed server is refused
/// where the tests, run as the owner, pass. Only the schema's own records
/// are read alone.
#[test]
fn every_table_is_granted_to_the_servers_role() {
    let read_only = ["schema_version", "schema_readers"];
    let grants = schema::grant_sql("app");
    let mut missing = Vec::new();
    for m in schema::MIGRATIONS {
        for part in m.split("CREATE TABLE IF NOT EXISTS agent_runtime.").skip(1) {
            let table: String = part
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if !read_only.contains(&table.as_str())
                && !grants.contains(&format!("agent_runtime.{table}"))
            {
                missing.push(table);
            }
        }
    }
    assert!(
        missing.is_empty(),
        "not granted to the server's role: {missing:?}"
    );
}
