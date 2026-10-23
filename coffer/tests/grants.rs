//! Grants against a real Postgres: granting, redeeming, expiry and
//! revoking, and the role an application runs as.

mod common;

use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

use agent_coffer::{Coffer, Error, FileStore, GrantRequest, MAX_TTL, schema};

/// A broker over a file holding one secret, `support_mailbox`.
async fn coffer(db_url: &str) -> Coffer<FileStore> {
    let path = std::env::temp_dir().join(format!(
        "coffer-grants-{}",
        db_url.rsplit('/').next().unwrap()
    ));
    std::fs::write(&path, "support_mailbox = hunter2\n").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    Coffer::new(FileStore::new(path), common::pool(db_url))
}

fn request<'a>(holder: &'a str, tool: &'a str) -> GrantRequest<'a> {
    GrantRequest {
        secret: "support_mailbox",
        holder,
        tool,
        purpose: "reply to the customer in ticket 812",
        ttl: Duration::from_secs(600),
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_grant_is_redeemed_only_by_its_holder_and_tool() {
    let url = common::fresh_db().await;
    let coffer = coffer(&url).await;

    let grant = coffer.grant(&request("run-1", "send_email")).await.unwrap();
    assert_eq!(grant.uses, 0);
    let lasts = grant.expires_at.duration_since(grant.created_at).unwrap();
    assert_eq!(lasts, Duration::from_secs(600));

    let (secret, used) = coffer
        .redeem("run-1", "send_email", "support_mailbox")
        .await
        .unwrap();
    assert_eq!(secret.expose(), "hunter2");
    assert_eq!((used.id.as_str(), used.uses), (grant.id.as_str(), 1));
    assert!(used.last_used_at.is_some());

    // Another holder, another tool or another secret gets nothing.
    for (holder, tool, secret) in [
        ("run-2", "send_email", "support_mailbox"),
        ("run-1", "web_fetch", "support_mailbox"),
        ("run-1", "send_email", "other_secret"),
    ] {
        let err = coffer.redeem(holder, tool, secret).await.unwrap_err();
        assert!(matches!(err, Error::NoGrant { .. }), "{err}");
    }
    // A granted secret the store does not have.
    let mut req = request("run-1", "send_email");
    req.secret = "not_in_the_file";
    coffer.grant(&req).await.unwrap();
    let err = coffer
        .redeem("run-1", "send_email", "not_in_the_file")
        .await
        .unwrap_err();
    assert!(matches!(err, Error::NotFound(_)), "{err}");
}

#[tokio::test(flavor = "multi_thread")]
async fn expired_and_revoked_grants_are_refused() {
    let url = common::fresh_db().await;
    let coffer = coffer(&url).await;
    let owner = common::connect(&url).await;

    let grant = coffer.grant(&request("run-1", "send_email")).await.unwrap();
    owner
        .execute(
            "UPDATE agent_coffer.grants SET created_at = now() - interval '2 hours',
                 expires_at = now() - interval '1 second' WHERE id = $1",
            &[&grant.id],
        )
        .await
        .unwrap();
    let err = coffer
        .redeem("run-1", "send_email", "support_mailbox")
        .await
        .unwrap_err();
    assert!(matches!(err, Error::NoGrant { .. }), "expired: {err}");

    // Revoking one grant.
    let grant = coffer.grant(&request("run-1", "send_email")).await.unwrap();
    assert!(coffer.revoke(&grant.id, "changed my mind").await.unwrap());
    assert!(!coffer.revoke(&grant.id, "again").await.unwrap());
    assert!(
        coffer
            .redeem("run-1", "send_email", "support_mailbox")
            .await
            .is_err()
    );

    // Revoking a holder: only its grants.
    coffer.grant(&request("run-1", "send_email")).await.unwrap();
    coffer.grant(&request("run-1", "web_fetch")).await.unwrap();
    coffer.grant(&request("run-2", "send_email")).await.unwrap();
    assert_eq!(coffer.revoke_holder("run-1", "run ended").await.unwrap(), 2);
    assert!(
        coffer
            .redeem("run-1", "web_fetch", "support_mailbox")
            .await
            .is_err()
    );
    assert!(
        coffer
            .redeem("run-2", "send_email", "support_mailbox")
            .await
            .is_ok()
    );

    // Revoking everything.
    assert_eq!(coffer.revoke_all("stop everything").await.unwrap(), 1);
    assert!(
        coffer
            .redeem("run-2", "send_email", "support_mailbox")
            .await
            .is_err()
    );

    // The record keeps every grant and why it ended.
    let all = coffer.grants("run-1").await.unwrap();
    assert_eq!(all.len(), 4);
    assert!(
        all.iter()
            .all(|g| g.revoked_at.is_some() || g.id == all[0].id)
    );
    assert_eq!(all[1].revoked_reason.as_deref(), Some("changed my mind"));
    assert_eq!(all[3].revoked_reason.as_deref(), Some("run ended"));
}

#[tokio::test(flavor = "multi_thread")]
async fn bad_requests_are_refused() {
    let url = common::fresh_db().await;
    let coffer = coffer(&url).await;
    let mut cases = Vec::new();
    for (holder, tool, purpose) in [("", "t", "p"), ("h", " ", "p"), ("h", "t", "")] {
        let mut req = request(holder, tool);
        req.purpose = purpose;
        cases.push(req);
    }
    let mut req = request("h", "t");
    req.secret = "no spaces";
    cases.push(req.clone());
    req.secret = "support_mailbox";
    req.ttl = MAX_TTL + Duration::from_secs(1);
    cases.push(req.clone());
    req.ttl = Duration::ZERO;
    cases.push(req);
    for req in cases {
        let err = coffer.grant(&req).await.unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "{req:?}: {err}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn the_application_role_can_grant_and_revoke_but_not_delete() {
    let url = common::fresh_db().await;
    let owner = common::connect(&url).await;
    owner
        .batch_execute(
            "DO $$ BEGIN
                 IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'coffer_test_app') THEN
                     CREATE ROLE coffer_test_app LOGIN PASSWORD 'app';
                 END IF;
             END $$;",
        )
        .await
        .unwrap();
    owner
        .batch_execute(&schema::grant_sql("coffer_test_app"))
        .await
        .unwrap();
    let db = url.rsplit('/').next().unwrap();
    owner
        .batch_execute(&format!(
            "GRANT CONNECT ON DATABASE {db} TO coffer_test_app"
        ))
        .await
        .unwrap();
    let app_url = format!(
        "postgres://coffer_test_app:app@127.0.0.1:{}/{db}",
        port(&url)
    );

    let coffer = coffer(&app_url).await;
    let grant = coffer.grant(&request("run-1", "send_email")).await.unwrap();
    coffer
        .redeem("run-1", "send_email", "support_mailbox")
        .await
        .unwrap();
    assert_eq!(coffer.revoke_holder("run-1", "done").await.unwrap(), 1);

    let app = common::connect(&app_url).await;
    let err = app
        .execute(
            "DELETE FROM agent_coffer.grants WHERE id = $1",
            &[&grant.id],
        )
        .await
        .unwrap_err();
    assert_eq!(
        err.code(),
        Some(&tokio_postgres::error::SqlState::INSUFFICIENT_PRIVILEGE),
        "{err:?}"
    );

    let err = app
        .execute("UPDATE agent_coffer.schema_version SET version = 99", &[])
        .await
        .unwrap_err();
    assert_eq!(
        err.code(),
        Some(&tokio_postgres::error::SqlState::INSUFFICIENT_PRIVILEGE),
        "{err:?}"
    );

    let err = app
        .execute("UPDATE agent_coffer.schema_readers SET oldest = 99", &[])
        .await
        .unwrap_err();
    assert_eq!(
        err.code(),
        Some(&tokio_postgres::error::SqlState::INSUFFICIENT_PRIVILEGE),
        "{err:?}"
    );

    // Migrating again changes nothing.
    let mut owner = common::connect(&url).await;
    schema::migrate(&mut owner).await.unwrap();
    assert_eq!(coffer.grants("run-1").await.unwrap().len(), 1);
}

/// A release migrates a schema a newer release left, with nothing to do,
/// as long as that release says it may: going back a release needs no
/// change to the database.
#[tokio::test(flavor = "multi_thread")]
async fn an_older_release_accepts_a_newer_schema_only_when_allowed() {
    let url = common::fresh_db().await;
    let mut owner = common::connect(&url).await;
    owner
        .batch_execute("INSERT INTO agent_coffer.schema_version (version) VALUES (99)")
        .await
        .unwrap();
    schema::migrate(&mut owner).await.unwrap();

    owner
        .batch_execute("UPDATE agent_coffer.schema_readers SET oldest = 99")
        .await
        .unwrap();
    let err = schema::migrate(&mut owner).await.unwrap_err();
    assert!(err.to_string().contains("upgrade agent-coffer"), "{err}");
}

/// The port in a URL like postgres://user:pw@host:port/db.
fn port(url: &str) -> &str {
    let after_at = url.rsplit_once('@').unwrap().1;
    let host_port = after_at.split('/').next().unwrap();
    host_port.rsplit_once(':').unwrap().1
}
