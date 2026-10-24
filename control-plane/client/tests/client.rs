//! The client against `openapi.json` and a running server: every operation
//! the description lists is the client's or named as not an
//! application's, the webhook check takes what the server signs, and every
//! method's answer reads as its record.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use agentfellows_client::{
    Client, Error, GradeInput, GroupInput, NOT_HERE, NewBudget, NewHold, NewMember, NewRun,
    OPERATIONS, Place, Profile, RoleInput, RunsQuery, Settings, Tier, Tool, webhook,
};
use agentfellows_server::{Api, OPENAPI, pool, router};
use runtime::audit::Actor;
use runtime::keys::{self, SCOPES};
use serde_json::{Value, json};

#[test]
fn every_operation_is_the_clients_or_named() {
    let spec: Value = serde_json::from_str(OPENAPI).unwrap();
    let described: BTreeSet<String> = spec["paths"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|item| item.as_object().unwrap().values())
        .map(|op| op["operationId"].as_str().unwrap().to_string())
        .collect();
    let covered: BTreeSet<String> = OPERATIONS
        .iter()
        .map(|s| s.to_string())
        .chain(NOT_HERE.iter().map(|(s, _)| s.to_string()))
        .collect();
    assert_eq!(
        described, covered,
        "a new operation needs a method, or a reason in NOT_HERE"
    );
}

#[test]
fn the_webhook_check_takes_what_the_server_signs() {
    let body = br#"{"tool":"posts.draft"}"#;
    let header = runtime::gateway::sign("whs_secret", 1_000, body);
    assert!(webhook::verify("whs_secret", &header, body, 1_100));
    assert!(!webhook::verify("whs_other", &header, body, 1_100));
    assert!(!webhook::verify("whs_secret", &header, b"{}", 1_100));
    assert!(!webhook::verify("whs_secret", &header, body, 1_000 + 301));
    assert!(!webhook::verify("whs_secret", "t=1000", body, 1_000));
}

static MADE: AtomicU64 = AtomicU64::new(0);
const ORIGIN: &str = "http://localhost:7080";

async fn connect(url: &str) -> tokio_postgres::Client {
    let (client, conn) = tokio_postgres::connect(url, tokio_postgres::NoTls)
        .await
        .expect("Postgres for tests: docker compose up -d --wait, in control-plane/");
    tokio::spawn(conn);
    client
}

/// A server on a free port, on a database of its own with one project and
/// a key with every scope. No worker runs: asked-for runs stay queued.
async fn start() -> (String, String) {
    let server = std::env::var("AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5439/postgres".into());
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = MADE.fetch_add(1, Ordering::Relaxed);
    let name = format!("fella_client_test_{}_{nanos}_{n}", std::process::id());
    connect(&server)
        .await
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let url = format!("{}/{name}", server.rsplit_once('/').unwrap().0);
    runtime::schema::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    let keys_of = Arc::new(|_: &str| Some("unused".to_string()));
    let api = Api::new(pool(&url).unwrap(), ORIGIN, keys_of)
        .await
        .unwrap();
    let mut conn = api.pool.get().await.unwrap();
    let tx = conn.transaction().await.unwrap();
    let project = keys::create_project(&tx, &Actor::owner(), "Desk")
        .await
        .unwrap();
    let all: Vec<String> = SCOPES.iter().map(|s| s.to_string()).collect();
    let key = keys::create_key(&tx, &Actor::owner(), &project.id, "first key", &all)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    drop(conn);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router(api)).await.unwrap() });
    (addr, key.secret)
}

/// The error's code, for a call that must be refused.
fn code<T: std::fmt::Debug>(r: Result<T, Error>) -> String {
    r.expect_err("refused").code().unwrap_or("none").to_string()
}

#[tokio::test]
async fn every_method_reads_its_answer() {
    let (addr, key) = start().await;
    let fella = Client::new(&addr, &key);

    fella.health().await.unwrap();
    assert_eq!(
        fella.openapi().await.unwrap()["info"]["title"],
        "fella-server"
    );
    assert!(fella.metrics().await.unwrap().contains("requests"));
    assert_eq!(fella.project().await.unwrap().name, "Desk");

    let made = fella.create_key("reader", &["runs:read"]).await.unwrap();
    assert!(made.secret.starts_with("af_"));
    assert_eq!(fella.keys().await.unwrap().len(), 2);
    assert!(
        fella
            .revoke_key(&made.key.id)
            .await
            .unwrap()
            .revoked_at
            .is_some()
    );
    let stranger = Client::new(&addr, &made.secret);
    assert_eq!(code(stranger.project().await), "unauthenticated");

    // The organisation.
    let grade = fella
        .create_grade(&GradeInput {
            slug: "writer".into(),
            name: "Writer".into(),
            level: 1,
            max_tier: Some(2),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut changed = grade.input.clone();
    changed.name = "Senior writer".into();
    assert_eq!(
        fella
            .replace_grade(&grade.id, &changed)
            .await
            .unwrap()
            .input
            .name,
        "Senior writer"
    );
    assert_eq!(fella.grades().await.unwrap().len(), 1);
    let role = fella
        .create_role(&RoleInput {
            slug: "writer".into(),
            name: "Writer".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    fella.replace_role(&role.id, &role.input).await.unwrap();
    assert_eq!(fella.roles().await.unwrap().len(), 1);
    let group = fella
        .create_group(&GroupInput {
            name: "Newsroom".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    let ada = fella
        .add_member(&NewMember {
            kind: "agent".into(),
            person_id: None,
            place: Place {
                name: "Ada".into(),
                group_id: Some(group.id.clone()),
                grade_id: Some(grade.id.clone()),
                ..Default::default()
            },
        })
        .await
        .unwrap();
    assert_eq!(ada.status, "active");
    let led = fella
        .replace_group(
            &group.id,
            &GroupInput {
                name: "Newsroom".into(),
                parent_id: None,
                lead_id: Some(ada.id.clone()),
            },
        )
        .await
        .unwrap();
    assert_eq!(led.input.lead_id.as_deref(), Some(ada.id.as_str()));
    assert_eq!(fella.groups().await.unwrap().len(), 1);
    let moved = fella
        .move_member(
            &ada.id,
            &Place {
                name: "Ada".into(),
                group_id: Some(group.id.clone()),
                role_id: Some(role.id.clone()),
                grade_id: Some(grade.id.clone()),
                manager_id: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(moved.place.role_id.as_deref(), Some(role.id.as_str()));
    assert_eq!(fella.members().await.unwrap().len(), 1);

    // Agents.
    let tool = fella
        .add_tool(&Tool {
            name: "posts.draft".into(),
            kind: "webhook".into(),
            url: "http://127.0.0.1:9/draft".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(tool.approval_hours, 48);
    assert_eq!(fella.tools().await.unwrap().len(), 1);
    let profile = fella
        .create_profile(&Profile {
            name: "Local".into(),
            kind: "compatible".into(),
            service_url: "http://127.0.0.1:9".into(),
            key_env: "AW_LOCAL_KEY".into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(fella.profiles().await.unwrap().len(), 1);
    let tier = Tier {
        model: "qwen3.5:9b".into(),
        profile_id: profile.id.clone(),
        harness: "pi".into(),
        ..Default::default()
    };
    assert_eq!(
        fella.set_tier(1, Some(&tier)).await.unwrap().unwrap().tier,
        1
    );
    assert_eq!(fella.tiers().await.unwrap().len(), 1);
    assert_eq!(fella.set_tier(1, None).await.unwrap(), None);
    let settings = Settings {
        instructions: "Write short posts.".into(),
        profile_id: Some(profile.id.clone()),
        model: Some("qwen3.5:9b".into()),
        daily_budget_usd: 1.0,
        tools: Some(vec!["posts.draft".into()]),
        ..Default::default()
    };
    assert_eq!(
        fella
            .revise_agent(&ada.id, &settings)
            .await
            .unwrap()
            .revision,
        1
    );
    let mut longer = settings.clone();
    longer.run_minutes = 30;
    fella.revise_agent(&ada.id, &longer).await.unwrap();
    assert_eq!(fella.agent(&ada.id).await.unwrap().settings.run_minutes, 30);
    assert_eq!(fella.revisions(&ada.id).await.unwrap().len(), 2);
    let restored = fella.restore_agent(&ada.id, 1).await.unwrap();
    assert_eq!((restored.revision, restored.settings.run_minutes), (3, 15));

    // Runs, budgets and holds.
    let budget = fella
        .set_budget(&NewBudget {
            scope: "label".into(),
            scope_id: "story:1".into(),
            period: "month".into(),
            limit_usd: 0.5,
        })
        .await
        .unwrap();
    assert_eq!(budget.spent_usd, 0.0);
    let ask = NewRun::new(&ada.id, "Write a post.").label("story:1");
    let run = fella.request_run(&ask, Some("ask-1")).await.unwrap();
    assert_eq!((run.status.as_str(), run.budget_usd), ("queued", 0.5));
    let again = fella.request_run(&ask, Some("ask-1")).await.unwrap();
    assert_eq!(again.id, run.id, "the same key asks once");
    assert_eq!(fella.run(&run.id).await.unwrap().labels, vec!["story:1"]);
    let listed = fella
        .runs(&RunsQuery {
            label: Some("story:1".into()),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        fella.stop_run(&run.id).await.unwrap().outcome.as_deref(),
        Some("stopped")
    );
    assert_eq!(fella.budgets().await.unwrap().len(), 1);
    fella.remove_budget(&budget.id).await.unwrap();
    let paused = fella
        .set_member_status(&ada.id, "paused", "a test")
        .await
        .unwrap();
    assert_eq!(paused.status, "paused");
    let held = fella
        .request_run(&NewRun::new(&ada.id, "Write another."), None)
        .await
        .unwrap();
    assert_eq!(held.outcome.as_deref(), Some("refused"));
    let hold = fella
        .set_hold(&NewHold {
            kind: "stop_all".into(),
            group_id: None,
            reason: "a test".into(),
        })
        .await
        .unwrap();
    assert_eq!(fella.holds().await.unwrap().len(), 1);
    fella.clear_hold(&hold.id).await.unwrap();

    // The gateway's settings, proposals and connectors.
    let policy = json!({ "rules": [{ "kind": "max_calls", "id": "two", "tool": "posts.draft", "per_run": 2 }] });
    assert_eq!(fella.set_policy(&policy).await.unwrap(), policy);
    assert_eq!(fella.policy().await.unwrap(), policy);
    assert!(
        fella
            .new_webhook_secret()
            .await
            .unwrap()
            .starts_with("whs_")
    );
    assert!(
        fella
            .proposals(Some("pending"), Some(10))
            .await
            .unwrap()
            .is_empty()
    );
    let nobody = "0196f6a2-0000-7000-8000-000000000001";
    assert_eq!(code(fella.proposal(nobody).await), "not_found");
    let connectors = fella.connectors().await.unwrap();
    assert_eq!(connectors.connectors[0].name, "web");
    assert_eq!(connectors.store.status, "down", "no broker runs here");

    // A person: invited, a passkey registered and signed in with, and
    // what only a person may do.
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let origin = url::Url::parse(ORIGIN).unwrap();
    let invited = fella.invite_person("Rosa").await.unwrap();
    let started = fella.start_registration(&invited.invite).await.unwrap();
    let made = device
        .do_registration(
            origin.clone(),
            serde_json::from_value(started.options).unwrap(),
        )
        .unwrap();
    let joined = fella
        .finish_registration(&started.ceremony, &json!(made), Some("laptop"))
        .await
        .unwrap();
    assert!(joined.session.starts_with("fs_"));
    assert_eq!(fella.people().await.unwrap()[0].passkeys, 1);
    let started = fella.start_sign_in(&joined.person.id).await.unwrap();
    let signed = device
        .do_authentication(origin, serde_json::from_value(started.options).unwrap())
        .unwrap();
    let rosa = fella
        .finish_sign_in(&started.ceremony, &json!(signed))
        .await
        .unwrap();
    let as_rosa = fella.with_key(&rosa.session);
    assert_eq!(
        code(
            fella
                .put_connector_secret("web", "brave_search_api_key", "brv")
                .await
        ),
        "forbidden",
        "never an API key"
    );
    assert_eq!(
        code(
            as_rosa
                .put_connector_secret("web", "brave_search_api_key", "brv")
                .await
        ),
        "broker",
        "a person's reaches the broker, which is not running"
    );
    assert_eq!(
        code(
            as_rosa
                .check_connector_secret("web", "brave_search_api_key")
                .await
        ),
        "broker"
    );
    assert_eq!(
        code(
            as_rosa
                .remove_connector_secret("web", "brave_search_api_key")
                .await
        ),
        "broker"
    );
    assert_eq!(
        code(as_rosa.start_decision(nobody, None, "approve").await),
        "not_found"
    );
    assert_eq!(
        code(
            fella
                .finish_decision(nobody, "nope", &json!({}), "approve")
                .await
        ),
        "invalid"
    );
    as_rosa.sign_out().await.unwrap();
    assert_eq!(code(as_rosa.project().await), "unauthenticated");

    let page = fella.audit(None, Some(500)).await.unwrap();
    assert!(page.events.iter().any(|e| e.action == "member.paused"));
    let older = fella
        .audit(Some(page.events[0].seq), Some(1))
        .await
        .unwrap();
    assert_eq!(older.events.len(), 1);
    assert!(fella.verify_audit().await.unwrap().ok);
}
