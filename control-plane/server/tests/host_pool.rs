//! RFC 0062, section 4a: a pool of sandbox hosts started on demand. A real
//! server and its worker, a stand-in for Hetzner Cloud's API, and a
//! stand-in agent-workspace that answers as the host the stand-in Hetzner
//! "started". In a test binary of its own: the pool is the server
//! process's, set once.

// This binary uses a few of the shared stand-in's helpers.
#[allow(dead_code)]
mod common;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agentfellows_server::{Api, pool, router};
use axum::extract::{Path, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use reqwest::StatusCode;
use runtime::audit::Actor;
use runtime::keys::{self, SCOPES};
use serde_json::{Value, json};

/// What the stand-in Hetzner was asked to do.
#[derive(Default)]
struct Cloud {
    next_id: i64,
    /// Servers by id: name, label value, user_data.
    servers: Vec<(i64, String, String, String)>,
    created: usize,
    deleted: Vec<i64>,
    released: usize,
}

type Shared = Arc<Mutex<Cloud>>;

async fn reserve(State(c): State<Shared>) -> Json<Value> {
    let mut c = c.lock().unwrap();
    c.next_id += 1;
    Json(json!({ "primary_ip": { "id": c.next_id, "ip": "127.0.0.1" } }))
}

async fn create(State(c): State<Shared>, Json(body): Json<Value>) -> Json<Value> {
    let mut c = c.lock().unwrap();
    c.next_id += 1;
    let id = c.next_id;
    let label = body["labels"]["agentfellows-pool"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let name = body["name"].as_str().unwrap_or_default().to_string();
    let user_data = body["user_data"].as_str().unwrap_or_default().to_string();
    c.servers.push((id, name, label, user_data));
    c.created += 1;
    Json(json!({ "server": { "id": id } }))
}

async fn list(State(c): State<Shared>) -> Json<Value> {
    let c = c.lock().unwrap();
    let servers: Vec<Value> = c
        .servers
        .iter()
        .map(|(id, name, _, _)| {
            json!({ "id": id, "name": name, "created": "2026-12-12T00:00:00Z",
                    "public_net": { "ipv4": { "ip": "127.0.0.1" } } })
        })
        .collect();
    Json(json!({ "servers": servers }))
}

async fn remove(State(c): State<Shared>, Path(id): Path<i64>) -> StatusCode {
    let mut c = c.lock().unwrap();
    c.servers.retain(|s| s.0 != id);
    c.deleted.push(id);
    StatusCode::NO_CONTENT
}

async fn release(State(c): State<Shared>) -> StatusCode {
    c.lock().unwrap().released += 1;
    StatusCode::NO_CONTENT
}

async fn types() -> Json<Value> {
    Json(json!({ "server_types": [{ "prices": [
        { "location": "fsn1", "price_hourly": { "gross": "0.0290" } }] }] }))
}

async fn stand_in_hetzner() -> (String, Shared) {
    let cloud: Shared = Arc::default();
    let app = Router::new()
        .route("/primary_ips", post(reserve))
        .route("/primary_ips/{id}", delete(release))
        .route("/servers", post(create).get(list))
        .route("/servers/{id}", delete(remove))
        .route("/server_types", get(types))
        .with_state(cloud.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, cloud)
}

async fn connect(url: &str) -> tokio_postgres::Client {
    let (client, conn) = tokio_postgres::connect(url, tokio_postgres::NoTls)
        .await
        .unwrap();
    tokio::spawn(conn);
    client
}

/// A server on a database of its own, with its worker, as the other server
/// tests start one: its address, a key with every scope, the database.
async fn start_server() -> (String, String, String) {
    let server = std::env::var("AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5439/postgres".into());
    let name = format!("fella_server_test_{}_pool", std::process::id());
    connect(&server)
        .await
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let url = format!("{}/{name}", server.rsplit_once('/').unwrap().0);
    runtime::schema::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    agent_herald::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    agent_shift::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    agent_lore::migrate(&mut connect(&url).await).await.unwrap();

    let keys_lookup: runtime::profiles::KeyLookup =
        Arc::new(|_: &str, _: &str| Some(common::KEY.to_string()));
    let mut api = Api::new(pool(&url).unwrap(), "http://localhost:7080", keys_lookup)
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
    api.tools_url = format!("{addr}/v1/tools");
    api.wakes = Some(
        runtime::wakes::start_with(
            &url,
            api.pool.clone(),
            None,
            runtime::wakes::Places::default(),
            api.http.clone(),
            std::future::pending(),
        )
        .await
        .unwrap(),
    );
    tokio::spawn(agentfellows_server::run_worker(
        api.clone(),
        Duration::from_millis(20),
    ));
    tokio::spawn(async move { axum::serve(listener, router(api)).await.unwrap() });
    (addr, key.secret, url)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pool_starts_a_host_when_runs_wait_and_deletes_it_idle() {
    let (hetzner, cloud) = stand_in_hetzner().await;
    // The host the stand-in Hetzner starts answers here, over plain HTTP,
    // as the stand-in agent-workspace.
    let aw = common::Fake::start().await;
    let port: u16 = aw.url.rsplit(':').next().unwrap().parse().unwrap();
    let dir = std::env::temp_dir().join(format!("pool-{}", std::process::id()));
    let host_pool = runtime::host_pool::start(runtime::host_pool::Config {
        token: "test-token".into(),
        api: hetzner,
        server_type: "cpx31".into(),
        location: "fsn1".into(),
        image: "ubuntu-24.04".into(),
        min: 0,
        max: 1,
        runs_per_host: 1,
        name: "test-pool".into(),
        dir: dir.clone(),
        port,
        scheme: "http".into(),
        registry: "registry.test".into(),
        version: "1.2.3".into(),
        model_url: "https://models.test".into(),
        model_key: "sk-test".into(),
    })
    .unwrap();
    let host_url = host_pool.url_of("127.0.0.1");
    aw.also_accept(&host_pool.key_for(&host_url));

    let (addr, key, db_url) = start_server().await;
    let call = |method: reqwest::Method, path: String, body: Option<Value>| {
        let req = reqwest::Client::new()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(&key);
        let req = if let Some(b) = body {
            req.json(&b)
        } else {
            req
        };
        async move {
            let r = req.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    // Until `done`, or panics with what was last seen.
    async fn until<F: std::future::Future<Output = (bool, String)>>(mut check: impl FnMut() -> F) {
        let mut last = String::new();
        for _ in 0..500 {
            let (done, seen) = check().await;
            if done {
                return;
            }
            last = seen;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("never: {last}");
    }

    // A quiet system starts no host.
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(cloud.lock().unwrap().created, 0);

    // A profile names the pool; an agent on it.
    let (status, profile) = call(
        reqwest::Method::POST,
        "/v1/profiles".into(),
        Some(json!({ "name": "Pool", "kind": "compatible", "service_url": "pool:hetzner", "key_env": "UNUSED" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{profile}");
    assert_eq!(profile["hosts"], json!(["pool:hetzner"]));
    let (_, agent) = call(
        reqwest::Method::POST,
        "/v1/members".into(),
        Some(json!({ "kind": "agent", "name": "Ada" })),
    )
    .await;
    let agent = agent["id"].as_str().unwrap().to_string();
    let (status, _) = call(
        reqwest::Method::PUT,
        format!("/v1/agents/{agent}/settings"),
        Some(
            json!({ "instructions": "Read.", "profile_id": profile["id"], "model": "qwen2.5:7b",
                     "harness": "talk", "daily_budget_usd": 5 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ask = || async {
        let (status, run) = call(
            reqwest::Method::POST,
            "/v1/runs".into(),
            Some(json!({ "agent_id": agent, "task": "Read and hang on." })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{run}");
        run["id"].as_str().unwrap().to_string()
    };
    let run_of = |id: String| async move {
        call(reqwest::Method::GET, format!("/v1/runs/{id}"), None)
            .await
            .1
    };

    // A run waits, saying so, while the pool starts a host...
    let first = ask().await;
    until(|| {
        let first = first.clone();
        async move {
            let r = run_of(first).await;
            (
                r["waiting_for"] == runtime::host_pool::WAITING,
                r.to_string(),
            )
        }
    })
    .await;
    // ...then runs on it once it answers.
    until(|| {
        let first = first.clone();
        async move {
            let r = run_of(first).await;
            (r["session_id"].is_string(), r.to_string())
        }
    })
    .await;
    let r = run_of(first.clone()).await;
    assert_eq!(r["host"], json!(host_url), "{r}");
    {
        let c = cloud.lock().unwrap();
        assert_eq!(c.created, 1);
        let (_, _, label, user_data) = &c.servers[0];
        assert_eq!(label, "test-pool");
        assert!(
            user_data.starts_with("#cloud-config") && user_data.contains("--docker-runtime runsc"),
            "{user_data}"
        );
        assert!(
            user_data.contains("registry.test/aw:1.2.3") && user_data.contains("BEGIN CERTIFICATE")
        );
    }

    // The ceiling holds: a second run waits, and no second host starts.
    let second = ask().await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let r = run_of(second.clone()).await;
    assert_eq!(r["waiting_for"], runtime::host_pool::WAITING, "{r}");
    assert_eq!(cloud.lock().unwrap().created, 1);

    // The first ends: the second takes the host.
    let (status, _) = call(
        reqwest::Method::POST,
        format!("/v1/runs/{first}/stop"),
        Some(json!({})),
    )
    .await;
    assert!(status.is_success());
    until(|| {
        let second = second.clone();
        async move {
            let r = run_of(second).await;
            (r["session_id"].is_string(), r.to_string())
        }
    })
    .await;

    // The health page names the pool.
    let (_, parts) = call(reqwest::Method::GET, "/v1/health/parts".into(), None).await;
    let pool_part = parts["parts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "sandbox host pool")
        .cloned();
    let pool_part = pool_part.unwrap_or_else(|| panic!("{parts}"));
    assert!(
        pool_part["detail"].as_str().unwrap().starts_with("1 ready"),
        "{pool_part}"
    );

    // Idle but early in its billed hour: kept.
    let (status, _) = call(
        reqwest::Method::POST,
        format!("/v1/runs/{second}/stop"),
        Some(json!({})),
    )
    .await;
    assert!(status.is_success());
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(
        cloud.lock().unwrap().deleted.is_empty(),
        "deleted early in its hour"
    );
    // Idle in the last minutes of its billed hour: deleted, and marked so.
    let db = connect(&db_url).await;
    db.execute(
        "UPDATE agent_runtime.pool_hosts SET created_at = now() - interval '55 minutes'",
        &[],
    )
    .await
    .unwrap();
    until(|| async { (!cloud.lock().unwrap().deleted.is_empty(), String::new()) }).await;
    let row = db
        .query_one(
            "SELECT status, reason FROM agent_runtime.pool_hosts ORDER BY created_at LIMIT 1",
            &[],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, String>(0), "gone");
    assert_eq!(
        row.get::<_, String>(1),
        "idle at the end of its billed hour"
    );

    // A server labelled as the pool's that it does not know, as after a
    // restart, is taken back.
    cloud.lock().unwrap().servers.push((
        999,
        "test-pool-host-left".into(),
        "test-pool".into(),
        String::new(),
    ));
    until(|| {
        let db = &db;
        async move {
            let n: i64 = db
                .query_one("SELECT count(*) FROM agent_runtime.pool_hosts WHERE name = 'test-pool-host-left' AND status <> 'gone'", &[])
                .await
                .unwrap()
                .get(0);
            (n == 1, format!("{n}"))
        }
    })
    .await;
    let _ = std::fs::remove_dir_all(dir);
}
