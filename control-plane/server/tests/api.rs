//! `/v1` against a running server: every operation in `openapi.json`
//! answers, keys and scopes decide what may be done, and changes are in
//! the audit chain as the key that made them.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use agentfellows_server::{Api, OPENAPI, pool, router};
use reqwest::StatusCode;
use runtime::audit::Actor;
use runtime::keys::{self, SCOPES};
use serde_json::{Value, json};

static MADE: AtomicU64 = AtomicU64::new(0);

fn server_url() -> String {
    std::env::var("AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5439/postgres".into())
}

async fn connect(url: &str) -> tokio_postgres::Client {
    let (client, conn) = tokio_postgres::connect(url, tokio_postgres::NoTls)
        .await
        .expect("Postgres for tests: docker compose up -d --wait, in control-plane/");
    tokio::spawn(conn);
    client
}

/// A server on a free port, on a database of its own with one project and
/// a key with every scope: its address and that key.
async fn start() -> (String, String) {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = MADE.fetch_add(1, Ordering::Relaxed);
    let name = format!("fella_server_test_{}_{nanos}_{n}", std::process::id());
    let server = server_url();
    connect(&server)
        .await
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let url = format!("{}/{name}", server.rsplit_once('/').unwrap().0);
    runtime::schema::migrate(&mut connect(&url).await)
        .await
        .unwrap();

    let api = Api::new(pool(&url).unwrap()).await.unwrap();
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

fn http() -> reqwest::Client {
    reqwest::Client::new()
}

#[tokio::test]
async fn every_operation_in_the_description_answers() {
    let (addr, _) = start().await;
    let spec: Value = serde_json::from_str(OPENAPI).unwrap();
    let mut operations = 0;
    for (path, item) in spec["paths"].as_object().unwrap() {
        for method in item.as_object().unwrap().keys() {
            operations += 1;
            let url = format!(
                "{addr}{}",
                path.replace("{id}", "0196f6a2-0000-7000-8000-000000000001")
            );
            let req = match method.as_str() {
                "get" => http().get(&url),
                "post" => http().post(&url).json(&json!({})),
                "delete" => http().delete(&url),
                other => panic!("{other} {path}: no test for this method"),
            };
            let status = req.send().await.unwrap().status();
            assert!(
                status != StatusCode::NOT_FOUND && status != StatusCode::METHOD_NOT_ALLOWED,
                "{method} {path}: {status}, so the route is missing"
            );
        }
    }
    assert_eq!(operations, 8);
    let served: Value = http()
        .get(format!("{addr}/v1/openapi.json"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(served, spec);
}

#[tokio::test]
async fn a_request_needs_a_valid_key() {
    let (addr, key) = start().await;
    assert_eq!(
        http()
            .get(format!("{addr}/v1/health"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    for auth in [
        None,
        Some("Basic abc"),
        Some("Bearer af_0000"),
        Some("Bearer sk-other"),
    ] {
        let mut req = http().get(format!("{addr}/v1/project"));
        if let Some(a) = auth {
            req = req.header("Authorization", a);
        }
        let resp = req.send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{auth:?}");
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["error"]["code"], "unauthenticated");
    }
    let project: Value = http()
        .get(format!("{addr}/v1/project"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(project["name"], "Desk");
}

#[tokio::test]
async fn keys_are_made_listed_and_revoked_within_their_scopes() {
    let (addr, key) = start().await;
    let made = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .json(&json!({ "name": "reader", "scopes": ["audit:read"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(made.status(), StatusCode::CREATED);
    let made: Value = made.json().await.unwrap();
    let reader = made["secret"].as_str().unwrap().to_string();
    let reader_id = made["key"]["id"].as_str().unwrap().to_string();

    // The reader may read the audit chain, and nothing else.
    let forbidden = http()
        .get(format!("{addr}/v1/keys"))
        .bearer_auth(&reader)
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    let body: Value = forbidden.json().await.unwrap();
    assert!(
        body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("keys:read")
    );

    // A key cannot give scopes it does not hold, nor unknown ones.
    let writer: Value = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .json(&json!({ "name": "writer", "scopes": ["keys:write"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let writer = writer["secret"].as_str().unwrap().to_string();
    let more = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&writer)
        .json(&json!({ "name": "more", "scopes": ["keys:write", "audit:read"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(more.status(), StatusCode::FORBIDDEN);
    for (body, status) in [
        (
            json!({ "name": "x", "scopes": ["runs:everything"] }),
            StatusCode::FORBIDDEN,
        ),
        (
            json!({ "name": "reader", "scopes": ["audit:read"] }),
            StatusCode::CONFLICT,
        ),
        (
            json!({ "name": "x", "scopes": [], "extra": 1 }),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let resp = http()
            .post(format!("{addr}/v1/keys"))
            .bearer_auth(&key)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), status, "{body}");
    }

    let listed: Value = http()
        .get(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let keys = listed["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 3);
    assert!(
        keys.iter()
            .all(|k| k.get("secret").is_none() && k.get("hash").is_none())
    );

    let revoked = http()
        .delete(format!("{addr}/v1/keys/{reader_id}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(revoked.status(), StatusCode::OK);
    let after = http()
        .get(format!("{addr}/v1/audit"))
        .bearer_auth(&reader)
        .send()
        .await
        .unwrap();
    assert_eq!(after.status(), StatusCode::UNAUTHORIZED, "revoked at once");
    let missing = http()
        .delete(format!(
            "{addr}/v1/keys/0196f6a2-0000-7000-8000-0000000000ff"
        ))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn the_audit_chain_is_read_by_page_and_verified() {
    let (addr, key) = start().await;
    for name in ["a", "b", "c"] {
        http()
            .post(format!("{addr}/v1/keys"))
            .bearer_auth(&key)
            .json(&json!({ "name": name, "scopes": ["audit:read"] }))
            .send()
            .await
            .unwrap();
    }
    // project.created, the first key's key.created, and three more.
    let page: Value = http()
        .get(format!("{addr}/v1/audit?limit=2"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let events = page["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["seq"], 5);
    assert_eq!(events[0]["action"], "key.created");
    assert_eq!(
        events[0]["actor"]["kind"], "key",
        "made with a key, recorded as it"
    );
    assert_eq!(events[0]["data"]["name"], "c");
    let rest: Value = http()
        .get(format!(
            "{addr}/v1/audit?before={}&limit=50",
            page["before"]
        ))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rest["events"].as_array().unwrap().len(), 3);
    assert_eq!(rest["before"], Value::Null, "the last page");

    let v: Value = http()
        .get(format!("{addr}/v1/audit/verify"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        (v["ok"].as_bool(), v["events"].as_i64()),
        (Some(true), Some(5))
    );
}

#[tokio::test]
async fn every_answer_carries_a_request_id() {
    let (addr, _) = start().await;
    let fresh = http()
        .get(format!("{addr}/v1/health"))
        .send()
        .await
        .unwrap();
    let id = fresh.headers()["x-request-id"]
        .to_str()
        .unwrap()
        .to_string();
    assert!(id.starts_with("req_") && id.len() == 4 + 24, "{id}");
    let given = http()
        .get(format!("{addr}/v1/project"))
        .header("X-Request-Id", "client-trace_42")
        .send()
        .await
        .unwrap();
    assert_eq!(
        given.status(),
        StatusCode::UNAUTHORIZED,
        "errors carry it too"
    );
    assert_eq!(given.headers()["x-request-id"], "client-trace_42");
    let odd = http()
        .get(format!("{addr}/v1/health"))
        .header("X-Request-Id", "has spaces and; more")
        .send()
        .await
        .unwrap();
    assert!(
        odd.headers()["x-request-id"]
            .to_str()
            .unwrap()
            .starts_with("req_")
    );
}

#[tokio::test]
async fn the_server_will_not_start_on_the_wrong_search_path() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = format!("fella_server_plain_{}_{nanos}", std::process::id());
    let server = server_url();
    connect(&server)
        .await
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let url = format!("{}/{name}", server.rsplit_once('/').unwrap().0);
    let plain = connect(&url).await;
    plain
        .batch_execute("CREATE TABLE public.audit_events (x int)")
        .await
        .unwrap();
    // Built by hand without the setting, as a mistaken program would.
    let cfg = deadpool_postgres::Config {
        url: Some(url),
        ..Default::default()
    };
    let wrong = cfg
        .create_pool(
            Some(deadpool_postgres::Runtime::Tokio1),
            tokio_postgres::NoTls,
        )
        .unwrap();
    let err = match Api::new(wrong).await {
        Ok(_) => panic!("the server started on another table"),
        Err(e) => e,
    };
    assert!(err.contains("public.audit_events"), "{err}");
}
