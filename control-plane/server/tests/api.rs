//! `/v1` against a running server: every operation in `openapi.json`
//! answers, keys and scopes decide what may be done, and changes are in
//! the audit chain as the key that made them.

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use agentfellows_server::{Api, OPENAPI, pool, router};
use reqwest::StatusCode;
use runtime::audit::Actor;
use runtime::keys::{self, SCOPES};
use serde_json::{Value, json};

static MADE: AtomicU64 = AtomicU64::new(0);

/// Every profile's key, for the fake agent-workspace.
fn fake_keys() -> runtime::profiles::KeyLookup {
    Arc::new(|_: &str, _: &str| Some(common::KEY.to_string()))
}

/// Where people's pages are, for their passkeys.
const ORIGIN: &str = "http://localhost:7080";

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
    let (addr, key, _) = start_on_db().await;
    (addr, key)
}

/// The same, and the database's URL, for a test that moves time on.
async fn start_on_db() -> (String, String, String) {
    let s = start_with_broker("http://127.0.0.1:9/").await;
    (s.addr, s.key, s.url)
}

/// A server started with its broker beside it.
struct Started {
    addr: String,
    key: String,
    url: String,
    /// The broker's secrets file, which a person's keys go into.
    secrets: std::path::PathBuf,
    /// The broker's socket, to ask it directly.
    socket: std::path::PathBuf,
}

/// A server, as `start_on_db`, with a `fella-broker` of its own on a
/// socket of its own, keeping keys in a file and searching the web at
/// `brave`.
async fn start_with_broker(brave: &str) -> Started {
    start_with_engines(brave, "http://127.0.0.1:9/").await
}

/// The same, with DeepSeek's search at `deepseek` too.
async fn start_with_engines(brave: &str, deepseek: &str) -> Started {
    start_with_search(brave, deepseek, "http://127.0.0.1:9/").await
}

/// The same, with Anthropic's search at `anthropic` too.
async fn start_with_search(brave: &str, deepseek: &str, anthropic: &str) -> Started {
    start_full(brave, deepseek, anthropic, None, None).await
}

/// The same, with every OAuth 2 sign-in and Google Drive at `google`.
async fn start_with_google(google: &str) -> Started {
    let off = "http://127.0.0.1:9/";
    start_full(off, off, off, Some(google), None).await
}

/// The same, looking services' domains up in the directory at `base`.
async fn start_with_directory(base: &str) -> Started {
    let off = "http://127.0.0.1:9/";
    start_full(off, off, off, None, Some(base)).await
}

/// The database `url` as the role a server runs as, which `fella-server
/// migrate` grants only what it needs: a grant left out fails a test here.
async fn as_app(url: &str) -> String {
    const ROLE: &str = "fella_test_app";
    let owner = connect(url).await;
    // The role is the whole server's, and tests start side by side.
    owner
        .batch_execute(&format!(
            "DO $$ BEGIN CREATE ROLE {ROLE} LOGIN PASSWORD '{ROLE}';
             EXCEPTION WHEN duplicate_object OR unique_violation THEN NULL; END $$"
        ))
        .await
        .unwrap();
    let grants = [
        runtime::schema::grant_sql(ROLE),
        agent_coffer::schema::grant_sql(ROLE),
        agent_herald::grant_sql(ROLE),
        agent_shift::grant_sql(ROLE),
        agent_lore::grant_sql(ROLE),
        agent_post::store::grant_sql(ROLE),
    ];
    owner.batch_execute(&grants.join("\n")).await.unwrap();
    let mut app = url::Url::parse(url).unwrap();
    app.set_username(ROLE).unwrap();
    app.set_password(Some(ROLE)).unwrap();
    app.to_string()
}

async fn start_full(
    brave: &str,
    deepseek: &str,
    anthropic: &str,
    google: Option<&str>,
    directory: Option<&str>,
) -> Started {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = MADE.fetch_add(1, Ordering::Relaxed);
    let name = format!("fella_server_test_{}_{nanos}_{n}", std::process::id());
    let server = server_url();
    common::sweep_left_behind(&server).await;
    connect(&server)
        .await
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let url = format!("{}/{name}", server.rsplit_once('/').unwrap().0);
    runtime::schema::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    agent_coffer::schema::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    agent_herald::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    agent_shift::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    agent_lore::migrate(&mut connect(&url).await).await.unwrap();
    {
        let mut c = connect(&url).await;
        let tx = c.transaction().await.unwrap();
        agent_post::store::migrate_in(&tx).await.unwrap();
        tx.commit().await.unwrap();
    }
    let app_url = as_app(&url).await;

    let dir = std::env::temp_dir().join(format!("fb-{}-{n}", std::process::id()));
    let (socket, secrets) = (dir.join("broker.sock"), dir.join("secrets"));
    let broker = agentfellows_server::broker::Broker::new(
        pool(&app_url).unwrap(),
        runtime::secrets::SecretStore::file(&secrets),
    )
    .with_search_url(runtime::web::Engine::Brave, brave)
    .with_search_url(runtime::web::Engine::DeepSeek, deepseek)
    .with_search_url(runtime::web::Engine::Anthropic, anthropic)
    .reading_private_pages()
    .with_mcp_on_this_machine()
    .with_places(agentfellows_server::broker::Places {
        user_home: dir.join("user"),
        programs: dir.join("programs"),
        never: vec![socket.clone(), secrets.clone()],
        search: "/usr/bin".into(),
        sweep: std::time::Duration::from_millis(200),
    });
    let broker = match google {
        // fal.ai's images are made at the same stand-in, to be saved in Drive.
        Some(g) => broker
            .with_oauth_at(g, "google_drive", g)
            .with_base("fal", g),
        None => broker,
    };
    let listener = agentfellows_server::broker::bind(&socket).unwrap();
    tokio::spawn(agentfellows_server::broker::serve(
        broker,
        listener,
        std::future::pending(),
    ));

    let mut api = Api::new(pool(&app_url).unwrap(), ORIGIN, fake_keys())
        .await
        .unwrap();
    api.directory = directory.map(agent_armory::directory::Directory::at);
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
    api.broker = runtime::broker::Client::new(&socket).unwrap();
    // Plugins' archives come from a server of the test's own (RFC 0053).
    api.plugins.allow_local = true;
    // Its webhooks and events go to servers of its own too.
    api.http = api.http.everywhere();
    api.notices_sent = Some(agentfellows_server::run_notices(&api.pool).await.unwrap());
    api.post = Some(
        agent_post::store::Store::open(&agent_post::store::in_schema(&app_url))
            .await
            .unwrap(),
    );
    api.wakes = Some(
        runtime::wakes::start_with(
            &app_url,
            api.pool.clone(),
            api.post.clone(),
            runtime::wakes::Places::default(),
            api.http.clone(),
            std::future::pending(),
        )
        .await
        .unwrap(),
    );
    tokio::spawn(agentfellows_server::run_worker(
        api.clone(),
        std::time::Duration::from_millis(20),
    ));
    tokio::spawn(async move { axum::serve(listener, router(api)).await.unwrap() });
    Started {
        addr,
        key: key.secret,
        url,
        secrets,
        socket,
    }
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
                path.replace("/v1/notifications/{id}", "/v1/notifications/1")
                    .replace("{id}", "0196f6a2-0000-7000-8000-000000000001")
                    .replace("{n}", "0")
                    .replace("{tier}", "1")
                    .replace("/v1/tools/{name}", "/v1/tools/posts.draft")
                    .replace("{name}", "web")
                    .replace("{secret}", "brave_search_api_key")
                    .replace("{record}", "1")
                    .replace("/v1/mcp-servers/{name}", "/v1/mcp-servers/tracker")
                    .replace("{provider}", "google")
                    .replace("{source}", "own")
            );
            let req = match method.as_str() {
                "get" => http().get(&url),
                "post" => http().post(&url).json(&json!({})),
                "delete" => http().delete(&url),
                "put" => http().put(&url).json(&json!({})),
                other => panic!("{other} {path}: no test for this method"),
            };
            let status = req.send().await.unwrap().status();
            assert!(
                status != StatusCode::NOT_FOUND && status != StatusCode::METHOD_NOT_ALLOWED,
                "{method} {path}: {status}, so the route is missing"
            );
        }
    }
    assert_eq!(operations, 257);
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

/// Every route the router serves, read from `src/lib.rs` itself: axum can
/// not list the routes of a built `Router`, so this reads the
/// `.route("path", get(..).put(..))` calls of `router` as text. Each is a
/// path and the methods chained after it, such as `("/v1/files/text",
/// "put")`.
fn served_routes() -> Vec<(String, String)> {
    let source = include_str!("../src/lib.rs");
    let from = source
        .find("pub fn router(")
        .expect("lib.rs has the router");
    // The function ends at the first closing brace in the first column.
    let body = &source[from..][..source[from..].find("\n}\n").expect("router ends")];
    let mut routes = Vec::new();
    for call in body.split(".route(").skip(1) {
        let path = call
            .trim_start()
            .strip_prefix('"')
            .and_then(|rest| rest.split('"').next())
            .expect("a route starts with its path")
            .to_string();
        // The methods are the names at depth 0 of the handler chain, which
        // ends where the route call's own parenthesis closes; nested calls
        // (`.layer(..)`) are at deeper depths and skipped.
        let after_path = &call[call.find(',').expect("a route has handlers") + 1..];
        let (mut depth, mut name) = (0_i32, String::new());
        for c in after_path.chars() {
            match c {
                '(' => {
                    if depth == 0
                        && ["get", "post", "put", "delete", "patch"].contains(&name.as_str())
                    {
                        routes.push((path.clone(), name.clone()));
                    }
                    depth += 1;
                    name.clear();
                }
                ')' => {
                    depth -= 1;
                    name.clear();
                    if depth < 0 {
                        break;
                    }
                }
                c if c.is_ascii_alphanumeric() || c == '_' => name.push(c),
                _ => name.clear(),
            }
        }
    }
    routes
}

#[test]
fn every_route_is_in_the_description() {
    let spec: Value = serde_json::from_str(OPENAPI).unwrap();
    let routes = served_routes();
    // A reader that finds nothing would pass for the wrong reason.
    assert!(routes.len() > 150, "found only {} routes", routes.len());
    let missing: Vec<String> = routes
        .iter()
        .filter(|(path, method)| spec["paths"][path.as_str()][method.as_str()].is_null())
        .map(|(path, method)| format!("{} {path}", method.to_uppercase()))
        .collect();
    assert!(
        missing.is_empty(),
        "served but not in openapi.json: {}",
        missing.join(", ")
    );
}

/// The API reference is read by feature (docs/features.md): every
/// operation's one tag is a feature the description lists, every feature
/// listed has an operation, and every feature is in one group.
#[test]
fn every_operation_belongs_to_one_feature() {
    let spec: Value = serde_json::from_str(OPENAPI).unwrap();
    let features: Vec<&str> = spec["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    let mut used = std::collections::BTreeSet::new();
    let mut wrong = Vec::new();
    for (path, item) in spec["paths"].as_object().unwrap() {
        for (method, op) in item.as_object().unwrap() {
            let tags: Vec<&str> = op["tags"]
                .as_array()
                .map(|t| t.iter().filter_map(Value::as_str).collect())
                .unwrap_or_default();
            match tags.as_slice() {
                [tag] if features.contains(tag) => {
                    used.insert(*tag);
                }
                _ => wrong.push(format!("{} {path}: {tags:?}", method.to_uppercase())),
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "not in exactly one listed feature: {}",
        wrong.join(", ")
    );
    let unused: Vec<&&str> = features.iter().filter(|f| !used.contains(**f)).collect();
    assert!(unused.is_empty(), "features with no operation: {unused:?}");

    // A reference that reads `x-tagGroups` hides a feature in no group, so
    // every feature is in exactly one, in the order the tags list them.
    let grouped: Vec<&str> = spec["x-tagGroups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["tags"].as_array().unwrap())
        .map(|t| t.as_str().unwrap())
        .collect();
    assert_eq!(
        grouped, features,
        "x-tagGroups lists each feature once, in order"
    );
}

/// Every read of files, knowledge and notes asks for a scope; a key that
/// may change the files may also read them; an unknown agent is not
/// found; a wrong inputs token is `unauthenticated`, like a wrong key.
#[tokio::test]
async fn reads_of_files_knowledge_and_notes_need_their_scope() {
    let (addr, key) = start().await;
    let agent = "0196f6a2-0000-7000-8000-000000000001";
    let reads = [
        "/v1/files".to_string(),
        "/v1/files/sharing?folder=Agents".to_string(),
        "/v1/files/versions?path=a.md".to_string(),
        "/v1/files/text?path=a.md".to_string(),
        format!("/v1/agents/{agent}/files"),
        "/v1/knowledge".to_string(),
        format!("/v1/agents/{agent}/knowledge-areas"),
        format!("/v1/agents/{agent}/core-notes"),
        "/v1/project/notes".to_string(),
    ];
    let get = |path: &str, key: &str| {
        http()
            .get(format!("{addr}{path}"))
            .bearer_auth(key.to_string())
            .send()
    };

    let (bare, _) = key_with(&addr, &key, "bare", &["agents:read"]).await;
    for path in &reads {
        let status = get(path, &bare).await.unwrap().status();
        assert_eq!(status, StatusCode::FORBIDDEN, "{path} without its scope");
    }
    let (reader, _) = key_with(&addr, &key, "reader", &["files:read"]).await;
    let (writer, _) = key_with(&addr, &key, "writer", &["files:write"]).await;
    for k in [&reader, &writer] {
        let status = get("/v1/files", k).await.unwrap().status();
        assert_ne!(status, StatusCode::FORBIDDEN, "files read with {k}");
    }
    for path in &reads[6..8] {
        let status = get(path, &key).await.unwrap().status();
        assert_eq!(status, StatusCode::NOT_FOUND, "{path} of an unknown agent");
    }

    let wrong: Value = http()
        .get(format!("{addr}/v1/runs/{agent}/inputs/0"))
        .bearer_auth("not-the-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(wrong["error"]["code"], "unauthenticated", "{wrong}");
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
            // Refused by the framework before the handler, in the API's
            // form all the same.
            json!({ "name": "x", "scopes": [], "extra": 1 }),
            StatusCode::BAD_REQUEST,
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
        let answer: Value = resp.json().await.unwrap();
        assert!(answer["error"]["code"].is_string(), "{answer}");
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
    // Several areas at once, the routine left out, and the day's counts.
    let get = async |path: &str| -> Value {
        http()
            .get(format!("{addr}{path}"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    };
    let both = get("/v1/audit?area=project,key&routine=false").await;
    assert_eq!(both["events"].as_array().unwrap().len(), 5);
    let keys = get("/v1/audit?area=key").await;
    assert_eq!(keys["events"].as_array().unwrap().len(), 4);
    let areas = get("/v1/audit/areas?days=1").await;
    assert!(
        areas["areas"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["area"] == "key" && a["events"] == 4 && a["routine"] == 0),
        "{areas}"
    );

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
    let err = match Api::new(wrong, ORIGIN, fake_keys()).await {
        Ok(_) => panic!("the server started on another table"),
        Err(e) => e,
    };
    assert!(err.contains("public.audit_events"), "{err}");
}

/// A person is invited with a key, registers a passkey with the invite,
/// signs in with the passkey, may then do what the project allows, and
/// signs out; every step is in the audit chain as that person.
#[tokio::test]
async fn a_person_registers_a_passkey_and_signs_in_with_it() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    use webauthn_rs::prelude::{CreationChallengeResponse, RequestChallengeResponse};

    let (addr, key) = start().await;
    let origin = url::Url::parse(ORIGIN).unwrap();
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));

    let invited = http()
        .post(format!("{addr}/v1/people"))
        .bearer_auth(&key)
        .json(&json!({ "name": "Rosa" }))
        .send()
        .await
        .unwrap();
    assert_eq!(invited.status(), StatusCode::CREATED);
    let invited: Value = invited.json().await.unwrap();
    let invite = invited["invite"].as_str().unwrap().to_string();
    let person_id = invited["person"]["id"].as_str().unwrap().to_string();
    assert!(invite.starts_with("fi_"));

    // Register: the invite is the only proof.
    let started: Value = http()
        .post(format!("{addr}/v1/passkeys/register/start"))
        .json(&json!({ "invite": invite }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let options: CreationChallengeResponse =
        serde_json::from_value(started["options"].clone()).unwrap();
    let credential = device.do_registration(origin.clone(), options).unwrap();
    let registered = http()
        .post(format!("{addr}/v1/passkeys/register/finish"))
        .json(
            &json!({ "ceremony": started["ceremony"], "credential": credential, "name": "laptop" }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), StatusCode::CREATED);
    let registered: Value = registered.json().await.unwrap();
    let session = registered["session"].as_str().unwrap().to_string();
    assert!(session.starts_with("fs_"));
    assert_eq!(registered["person"]["passkeys"], 1);

    // The invite is used up, and the ceremony cannot be answered twice.
    let again = http()
        .post(format!("{addr}/v1/passkeys/register/start"))
        .json(&json!({ "invite": invite }))
        .send()
        .await
        .unwrap();
    assert_eq!(again.status(), StatusCode::BAD_REQUEST);
    let replay = http()
        .post(format!("{addr}/v1/passkeys/register/finish"))
        .json(&json!({ "ceremony": started["ceremony"], "credential": credential }))
        .send()
        .await
        .unwrap();
    assert_eq!(replay.status(), StatusCode::BAD_REQUEST);

    // A person may do what the project allows, with no scope of their own.
    let people: Value = http()
        .get(format!("{addr}/v1/people"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(people["people"][0]["name"], "Rosa");

    // Sign in again with the same passkey.
    let started: Value = http()
        .post(format!("{addr}/v1/passkeys/sign-in/start"))
        .json(&json!({ "person_id": person_id }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let options: RequestChallengeResponse =
        serde_json::from_value(started["options"].clone()).unwrap();
    let assertion = device.do_authentication(origin.clone(), options).unwrap();
    let signed_in = http()
        .post(format!("{addr}/v1/passkeys/sign-in/finish"))
        .json(&json!({ "ceremony": started["ceremony"], "credential": assertion }))
        .send()
        .await
        .unwrap();
    assert_eq!(signed_in.status(), StatusCode::OK);
    let second: Value = signed_in.json().await.unwrap();
    let second = second["session"].as_str().unwrap().to_string();

    // Signing out ends that session at once, and only that one.
    let out = http()
        .post(format!("{addr}/v1/sign-out"))
        .bearer_auth(&second)
        .send()
        .await
        .unwrap();
    assert_eq!(out.status(), StatusCode::NO_CONTENT);
    let ended = http()
        .get(format!("{addr}/v1/project"))
        .bearer_auth(&second)
        .send()
        .await
        .unwrap();
    assert_eq!(ended.status(), StatusCode::UNAUTHORIZED);
    let still = http()
        .get(format!("{addr}/v1/project"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap();
    assert_eq!(still.status(), StatusCode::OK);

    let page: Value = http()
        .get(format!("{addr}/v1/audit"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let actions: Vec<(&str, &str)> = page["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["action"].as_str().unwrap(),
                e["actor"]["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        &actions[..6],
        &[
            ("person.signed_out", "person"),
            ("person.signed_in", "person"),
            // The first passkey comes with recovery codes.
            ("recovery_codes.made", "person"),
            ("person.signed_in", "person"),
            ("passkey.registered", "person"),
            ("person.invited", "key"),
        ]
    );
}

#[tokio::test]
async fn a_key_invites_only_the_first_person() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let (addr, key) = start().await;
    let invite = |token: String, name: &'static str| {
        let r = http()
            .post(format!("{addr}/v1/people"))
            .bearer_auth(token)
            .json(&json!({ "name": name }));
        async move {
            let r = r.send().await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap())
        }
    };
    // An invite kept back from before anyone had a passkey.
    let (status, kept) = invite(key.clone(), "Kept back").await;
    assert_eq!(status, StatusCode::CREATED);
    let session = signed_in_person(&addr, &key, "Rosa").await;

    let (status, refused) = invite(key.clone(), "Another").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let started: Value = http()
        .post(format!("{addr}/v1/passkeys/register/start"))
        .json(&json!({ "invite": kept["invite"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let credential = WebauthnAuthenticator::new(SoftPasskey::new(true))
        .do_registration(
            url::Url::parse(ORIGIN).unwrap(),
            serde_json::from_value(started["options"].clone()).unwrap(),
        )
        .unwrap();
    let late = http()
        .post(format!("{addr}/v1/passkeys/register/finish"))
        .json(&json!({ "ceremony": started["ceremony"], "credential": credential }))
        .send()
        .await
        .unwrap();
    assert_eq!(late.status(), StatusCode::FORBIDDEN);

    let (status, invited) = invite(session, "Ada").await;
    assert_eq!(status, StatusCode::CREATED, "{invited}");
}

#[tokio::test]
async fn a_removed_person_cannot_sign_in() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let (addr, key) = start().await;
    let send = |method: reqwest::Method, path: String, token: String, body: Value| {
        let r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(token)
            .json(&body);
        async move {
            let r = r.send().await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;
    let rosa = signed_in_person(&addr, &key, "Rosa").await;
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let ben = person_with_passkey(&addr, &rosa, "Ben", &mut device).await;
    let session = sign_in(&addr, &ben, &mut device).await;
    let path = format!("/v1/people/{ben}");
    let made = send(
        Method::POST,
        "/v1/recovery-codes".into(),
        session.clone(),
        json!({}),
    )
    .await
    .1;
    let code = made["recovery_codes"][0].as_str().unwrap().to_string();
    // A sign-in begun before the removal and finished after it.
    let started = send(
        Method::POST,
        "/v1/passkeys/sign-in/start".into(),
        String::new(),
        json!({ "person_id": ben }),
    )
    .await
    .1;
    let assertion = device
        .do_authentication(
            url::Url::parse(ORIGIN).unwrap(),
            serde_json::from_value(started["options"].clone()).unwrap(),
        )
        .unwrap();

    let (status, _) = send(Method::DELETE, path.clone(), key.clone(), Value::Null).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "never a key");
    // Invited by Rosa, Ben is an operator, who removes no one; as an admin
    // he is still refused removing himself.
    let (status, _) = send(Method::DELETE, path.clone(), session.clone(), Value::Null).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "never an operator");
    let (status, _) = send(
        Method::PUT,
        format!("{path}/role"),
        rosa.clone(),
        json!({ "role": "admin" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "Rosa makes Ben an admin");
    let (status, _) = send(Method::DELETE, path.clone(), session.clone(), Value::Null).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "never themselves");
    let (status, removed) = send(Method::DELETE, path.clone(), rosa.clone(), Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{removed}");
    assert!(removed["removed_at"].is_string(), "{removed}");

    let (status, _) = send(Method::GET, "/v1/project".into(), session, Value::Null).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "their session ended");
    for (path, body) in [
        (
            "/v1/passkeys/sign-in/finish",
            json!({ "ceremony": started["ceremony"], "credential": assertion }),
        ),
        ("/v1/passkeys/sign-in/start", json!({ "person_id": ben })),
        ("/v1/recovery-codes/sign-in", json!({ "code": code })),
    ] {
        let (status, answer) = send(Method::POST, path.into(), String::new(), body).await;
        assert!(status.is_client_error(), "{path}: {status} {answer}");
    }
    let (status, _) = send(Method::DELETE, path, rosa.clone(), Value::Null).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "already removed");
    let (status, _) = send(Method::GET, "/v1/project".into(), rosa, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_key_needs_the_people_scopes() {
    let (addr, key) = start().await;
    let made: Value = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .json(&json!({ "name": "reader", "scopes": ["people:read"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let reader = made["secret"].as_str().unwrap();
    let refused = http()
        .post(format!("{addr}/v1/people"))
        .bearer_auth(reader)
        .json(&json!({ "name": "Someone" }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let unknown = http()
        .post(format!("{addr}/v1/passkeys/register/start"))
        .json(&json!({ "invite": "fi_0000" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);
    let nobody = http()
        .post(format!("{addr}/v1/passkeys/sign-in/start"))
        .json(&json!({ "person_id": "0196f6a2-0000-7000-8000-0000000000ff" }))
        .send()
        .await
        .unwrap();
    assert_eq!(nobody.status(), StatusCode::NOT_FOUND);
}

/// Step 2 of RFC 0001, through the API alone: grades and a role the
/// application defines, two groups, a lead, three agents, and the tree's
/// rules refusing what breaks them.
#[tokio::test]
async fn an_organisation_is_built_through_the_api_alone() {
    let (addr, key) = start().await;
    let post = |path: &str, body: Value| {
        http()
            .post(format!("{addr}{path}"))
            .bearer_auth(&key)
            .json(&body)
            .send()
    };
    let made = |resp: reqwest::Response| async move {
        assert_eq!(resp.status(), StatusCode::CREATED);
        resp.json::<Value>().await.unwrap()
    };

    let lead_grade = made(
        post(
            "/v1/grades",
            json!({ "slug": "lead", "name": "Lead", "level": 3, "max_tier": 2,
                    "models": ["deepseek-*"], "daily_budget_max": 5 }),
        )
        .await
        .unwrap(),
    )
    .await;
    let specialist = made(
        post(
            "/v1/grades",
            json!({ "slug": "specialist", "name": "Specialist", "level": 1, "max_tier": 1 }),
        )
        .await
        .unwrap(),
    )
    .await;
    let writer_role = made(
        post(
            "/v1/roles",
            json!({ "slug": "writer", "name": "Writer", "tools": ["posts.draft"] }),
        )
        .await
        .unwrap(),
    )
    .await;
    let marketing = made(
        post("/v1/groups", json!({ "name": "Marketing" }))
            .await
            .unwrap(),
    )
    .await;
    let social = made(
        post(
            "/v1/groups",
            json!({ "name": "Social", "parent_id": marketing["id"] }),
        )
        .await
        .unwrap(),
    )
    .await;
    let ada = made(
        post(
            "/v1/members",
            json!({ "kind": "agent", "name": "Ada", "group_id": social["id"], "grade_id": lead_grade["id"] }),
        )
        .await
        .unwrap(),
    )
    .await;
    for name in ["Ben", "Cleo"] {
        made(
            post(
                "/v1/members",
                json!({ "kind": "agent", "name": name, "group_id": social["id"], "role_id": writer_role["id"],
                        "grade_id": specialist["id"], "manager_id": ada["id"] }),
            )
            .await
            .unwrap(),
        )
        .await;
    }
    let led = http()
        .put(format!(
            "{addr}/v1/groups/{}",
            social["id"].as_str().unwrap()
        ))
        .bearer_auth(&key)
        .json(&json!({ "name": "Social", "parent_id": marketing["id"], "lead_id": ada["id"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(led.status(), StatusCode::OK);

    // A rule broken through the API is refused, with what is wrong.
    let cycle = http()
        .put(format!("{addr}/v1/members/{}", ada["id"].as_str().unwrap()))
        .bearer_auth(&key)
        .json(&json!({ "name": "Ada", "group_id": marketing["id"], "manager_id": ada["id"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(cycle.status(), StatusCode::BAD_REQUEST);
    let why: Value = cycle.json().await.unwrap();
    let why = why["error"]["message"].as_str().unwrap();
    assert!(
        why.contains("answers to themself") && why.contains("Ada leads Social"),
        "{why}"
    );

    let members: Value = http()
        .get(format!("{addr}/v1/members"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(members["members"].as_array().unwrap().len(), 3);
    let groups: Value = http()
        .get(format!("{addr}/v1/groups"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(groups["groups"].as_array().unwrap().len(), 2);

    // A key without org:write may read, not change.
    let reader: Value = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .json(&json!({ "name": "org reader", "scopes": ["org:read"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let reader = reader["secret"].as_str().unwrap();
    let refused = http()
        .post(format!("{addr}/v1/groups"))
        .bearer_auth(reader)
        .json(&json!({ "name": "Sales" }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
}

/// The rest of step 2: an agent's settings, given through the API, are
/// checked against the catalog, the project's tiers and the agent's grade,
/// and kept as revisions.
#[tokio::test]
async fn agents_get_the_settings_their_grade_allows() {
    let (addr, key) = start().await;
    let send = |method: reqwest::Method, path: &str, body: Value| {
        http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(&key)
            .json(&body)
            .send()
    };
    let ok = |resp: reqwest::Response| async move {
        let status = resp.status();
        let body: Value = resp.json().await.unwrap();
        assert!(status.is_success(), "{status}: {body}");
        body
    };
    let post = reqwest::Method::POST;
    let put = reqwest::Method::PUT;

    for (name, kind, outside) in [
        ("web.search", "connector", true),
        ("posts.draft", "library", false),
    ] {
        ok(send(
            post.clone(),
            "/v1/tools",
            json!({ "name": name, "kind": kind, "outside": outside }),
        )
        .await
        .unwrap())
        .await;
    }
    let profile = ok(send(
        post.clone(),
        "/v1/profiles",
        json!({ "name": "Local", "kind": "compatible", "service_url": "http://127.0.0.1:7171", "key_env": "AW_LOCAL_KEY" }),
    )
    .await
    .unwrap())
    .await;
    for (tier, model) in [(1, "qwen2.5:7b"), (3, "qwen3:32b")] {
        ok(send(
            put.clone(),
            &format!("/v1/tiers/{tier}"),
            json!({ "model": model, "profile_id": profile["id"], "harness": "pi" }),
        )
        .await
        .unwrap())
        .await;
    }
    let grade = ok(send(
        post.clone(),
        "/v1/grades",
        json!({ "slug": "specialist", "name": "Specialist", "level": 1, "max_tier": 1,
                "daily_budget_max": 2, "tools": ["posts.draft"] }),
    )
    .await
    .unwrap())
    .await;
    let agent = ok(send(
        post.clone(),
        "/v1/members",
        json!({ "kind": "agent", "name": "Ben", "grade_id": grade["id"] }),
    )
    .await
    .unwrap())
    .await;
    let id = agent["id"].as_str().unwrap();

    let first = ok(send(
        put.clone(),
        &format!("/v1/agents/{id}/settings"),
        json!({ "instructions": "Draft posts.", "tier": 1, "daily_budget_usd": 1.5, "tools": ["posts.draft"] }),
    )
    .await
    .unwrap())
    .await;
    assert_eq!(first["revision"], 1);

    let refused = send(
        put.clone(),
        &format!("/v1/agents/{id}/settings"),
        json!({ "instructions": "Draft posts.", "tier": 3, "daily_budget_usd": 5, "tools": ["web.search"] }),
    )
    .await
    .unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let why: Value = refused.json().await.unwrap();
    let why = why["error"]["message"].as_str().unwrap();
    for says in [
        "up to T1, not T3",
        "at most $2 a day",
        "may not be given web.search",
    ] {
        assert!(why.contains(says), "{says}: {why}");
    }

    ok(send(
        put.clone(),
        &format!("/v1/agents/{id}/settings"),
        json!({ "instructions": "Draft short posts.", "tier": 1, "daily_budget_usd": 2, "tools": ["posts.draft"] }),
    )
    .await
    .unwrap())
    .await;
    let restored = ok(send(
        post.clone(),
        &format!("/v1/agents/{id}/restore"),
        json!({ "revision": 1 }),
    )
    .await
    .unwrap())
    .await;
    assert_eq!(restored["revision"], 3);
    assert_eq!(restored["settings"]["instructions"], "Draft posts.");
    let history: Value = http()
        .get(format!("{addr}/v1/agents/{id}/revisions"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(history["revisions"].as_array().unwrap().len(), 3);
}

/// A retried create carries the same idempotency key and gets the first
/// answer, without the work done twice; retries at the same moment make
/// one thing; the same key with another request is refused.
#[tokio::test]
async fn a_retried_create_is_done_once() {
    let (addr, key) = start().await;
    let create = |idem: &'static str, name: &'static str| {
        http()
            .post(format!("{addr}/v1/groups"))
            .bearer_auth(&key)
            .header("Idempotency-Key", idem)
            .json(&json!({ "name": name }))
            .send()
    };
    let first = create("make-marketing", "Marketing").await.unwrap();
    assert_eq!(first.status(), StatusCode::CREATED);
    let first: Value = first.json().await.unwrap();
    let again = create("make-marketing", "Marketing").await.unwrap();
    assert_eq!(
        again.status(),
        StatusCode::CREATED,
        "the first answer, again"
    );
    let again: Value = again.json().await.unwrap();
    assert_eq!(again, first);

    let other = create("make-marketing", "Sales").await.unwrap();
    assert_eq!(other.status(), StatusCode::BAD_REQUEST);
    let why: Value = other.json().await.unwrap();
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("different request")
    );

    // Five at once with one key: one group, five same answers.
    let mut racing = tokio::task::JoinSet::new();
    for _ in 0..5 {
        let (addr, key) = (addr.clone(), key.clone());
        racing.spawn(async move {
            http()
                .post(format!("{addr}/v1/groups"))
                .bearer_auth(&key)
                .header("Idempotency-Key", "make-sales")
                .json(&json!({ "name": "Sales" }))
                .send()
                .await
                .unwrap()
        });
    }
    let mut ids = Vec::new();
    while let Some(done) = racing.join_next().await {
        let r = done.unwrap();
        assert_eq!(r.status(), StatusCode::CREATED);
        ids.push(r.json::<Value>().await.unwrap()["id"].clone());
    }
    assert!(ids.windows(2).all(|w| w[0] == w[1]), "{ids:?}");

    let groups: Value = http()
        .get(format!("{addr}/v1/groups"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(groups["groups"].as_array().unwrap().len(), 2);
    let audit: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let made = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "group.created")
        .count();
    assert_eq!(made, 2, "each made once");

    let metrics = http()
        .get(format!("{addr}/v1/metrics"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    let replayed: u64 = metrics
        .lines()
        .find_map(|l| l.strip_prefix("fella_replayed_total "))
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(replayed, 5, "one retry and four racers: {metrics}");
    assert!(metrics.contains("# TYPE fella_requests_total counter"));
}

/// Step 3's start, through the API: a run asked for is queued, the kill
/// switch stops it and refuses the next with its sentence, and clearing it
/// lets runs start again.
#[tokio::test]
async fn runs_are_asked_for_and_the_kill_switch_holds_them() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let send = |method: reqwest::Method, path: &str, body: Value| {
        http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(&key)
            .json(&body)
            .send()
    };
    let post = reqwest::Method::POST;
    let profile: Value = send(
        post.clone(),
        "/v1/profiles",
        json!({ "name": "Fake", "kind": "compatible", "service_url": fake.url, "key_env": "AW_FAKE_KEY" }),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    let agent: Value = send(
        post.clone(),
        "/v1/members",
        json!({ "kind": "agent", "name": "Ben" }),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    let id = agent["id"].as_str().unwrap();
    let revised = send(
        reqwest::Method::PUT,
        &format!("/v1/agents/{id}/settings"),
        json!({ "instructions": "Draft posts.", "profile_id": profile["id"], "model": "qwen2.5:7b", "daily_budget_usd": 1 }),
    )
    .await
    .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);

    let ask = || async {
        let r = http()
            .post(format!("{addr}/v1/runs"))
            .bearer_auth(&key)
            .json(&json!({ "agent_id": id, "task": "hang around" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::CREATED);
        r.json::<Value>().await.unwrap()
    };
    let queued = ask().await;
    assert!(
        queued["status"] == "queued" || queued["status"] == "running",
        "{queued}"
    );

    let kill: Value = send(
        post.clone(),
        "/v1/holds",
        json!({ "kind": "stop_all", "reason": "checking something" }),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    let stopped: Value = http()
        .get(format!("{addr}/v1/runs/{}", queued["id"].as_str().unwrap()))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stopped["outcome"], "cancelled");
    let refused = ask().await;
    assert_eq!(refused["outcome"], "blocked");
    assert!(refused["reason"].as_str().unwrap().contains("kill switch"));

    let cleared = http()
        .delete(format!("{addr}/v1/holds/{}", kill["id"].as_str().unwrap()))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(cleared.status(), StatusCode::NO_CONTENT);
    assert_ne!(
        ask().await["outcome"],
        "blocked",
        "runs start again once cleared"
    );

    let metrics = http()
        .get(format!("{addr}/v1/metrics"))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(
        metrics.contains("fella_runs_requested_total 3"),
        "{metrics}"
    );
    assert!(metrics.contains("fella_runs_blocked_total 1"), "{metrics}");
}

#[tokio::test]
async fn a_past_run_is_imported_once_with_its_ledger_and_tool_calls() {
    let (addr, key) = start().await;
    let agent: Value = http()
        .post(format!("{addr}/v1/members"))
        .bearer_auth(&key)
        .json(&json!({ "kind": "agent", "name": "Ada" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let past = json!({
        "id": "0196f6a2-0000-7000-8000-0000000000aa",
        "agent_id": agent["id"],
        "task": "Find three posts about agent memory",
        "outcome": "done",
        "answer": "Found three.",
        "labels": ["story:7", "origin:story"],
        "created_by": { "kind": "human", "id": "owner" },
        "created_at": "2026-10-05T09:00:00Z",
        "started_at": "2026-10-05T09:00:02Z",
        "ended_at": "2026-10-05T09:01:40Z",
        "session_id": "s-1",
        "ledger": [
            { "seq": 3, "model": "deepseek-chat", "input_tokens": 900, "output_tokens": 100,
              "cost_usd": 0.0125, "occurred_at": "2026-10-05T09:00:30Z" },
            { "seq": 9, "model": "deepseek-chat", "input_tokens": 1200, "output_tokens": 300,
              "cost_usd": 0.0250, "occurred_at": "2026-10-05T09:01:20Z" }
        ],
        "tool_calls": [
            { "tool": "web.search", "arguments": { "query": "agent memory" },
              "result": { "results": [] }, "created_at": "2026-10-05T09:00:40Z" }
        ]
    });
    let import = |body: Value| {
        http()
            .post(format!("{addr}/v1/imports/runs"))
            .bearer_auth(&key)
            .json(&body)
            .send()
    };
    let first = import(past.clone()).await.unwrap();
    assert_eq!(first.status(), StatusCode::CREATED);
    let run: Value = first.json().await.unwrap();
    assert_eq!(run["id"], past["id"]);
    assert_eq!(run["status"], "ended");
    assert_eq!(run["outcome"], "done");
    assert_eq!(run["created_at"], "2026-10-05T09:00:00Z");
    assert!(
        (run["cost_usd"].as_f64().unwrap() - 0.0375).abs() < 1e-9,
        "{run}"
    );

    let again = import(past.clone()).await.unwrap();
    assert_eq!(
        again.status(),
        StatusCode::OK,
        "the same run twice is kept once"
    );
    assert_eq!(again.json::<Value>().await.unwrap(), run);

    // An outcome that was renamed is refused, and the message lists the
    // ones that are accepted.
    let mut old = past.clone();
    old["id"] = json!("0196f6a2-0000-7000-8000-0000000000ab");
    old["outcome"] = json!("refused");
    let refused = import(old).await.unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let why = refused.text().await.unwrap();
    assert!(
        why.contains("done, failed, cancelled, blocked"),
        "the message lists the outcomes: {why}"
    );

    let listed: Value = http()
        .get(format!("{addr}/v1/runs?label=story:7"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["runs"].as_array().unwrap().len(), 1, "{listed}");

    let mut wrong = past.clone();
    wrong["id"] = json!("0196f6a2-0000-7000-8000-0000000000ab");
    wrong["outcome"] = json!("completed");
    assert_eq!(
        import(wrong).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    let mut later = past.clone();
    later["id"] = json!("0196f6a2-0000-7000-8000-0000000000ac");
    later["ended_at"] = json!("2026-10-04T09:00:00Z");
    assert_eq!(
        import(later).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );

    let audit: Value = http()
        .get(format!("{addr}/v1/audit"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let imported: Vec<&Value> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "run.imported")
        .collect();
    assert_eq!(imported.len(), 1, "{audit}");
    assert!(
        !imported[0]["data"].to_string().contains("agent memory"),
        "no text"
    );
}

/// An agent on a profile served by the fake agent-workspace, and a way to
/// ask it for a run and wait for that run to end.
async fn agent_on(addr: &str, key: &str, fake: &common::Fake, budget: f64) -> String {
    let profile: Value = http()
        .post(format!("{addr}/v1/profiles"))
        .bearer_auth(key)
        .json(&json!({ "name": "Fake", "kind": "compatible", "service_url": fake.url, "key_env": "AW_FAKE_KEY" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let group: Value = http()
        .post(format!("{addr}/v1/groups"))
        .bearer_auth(key)
        .json(&json!({ "name": "Social" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let agent: Value = http()
        .post(format!("{addr}/v1/members"))
        .bearer_auth(key)
        .json(&json!({ "kind": "agent", "name": "Ben", "group_id": group["id"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = agent["id"].as_str().unwrap().to_string();
    let revised = http()
        .put(format!("{addr}/v1/agents/{id}/settings"))
        .bearer_auth(key)
        .json(&json!({ "instructions": "Draft posts.", "profile_id": profile["id"], "model": "qwen2.5:7b",
                        "daily_budget_usd": budget, "hosts": ["example.com"], "subagents": "server" }))
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);
    id
}

async fn ask_run(addr: &str, key: &str, agent: &str, task: &str) -> String {
    let r: Value = http()
        .post(format!("{addr}/v1/runs"))
        .bearer_auth(key)
        .header("Idempotency-Key", format!("ask-{task}"))
        .json(&json!({ "agent_id": agent, "task": task }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    r["id"].as_str().unwrap().to_string()
}

/// The run as it is once `until` holds, waiting up to five seconds.
async fn wait_run(addr: &str, key: &str, id: &str, until: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..250 {
        let run: Value = http()
            .get(format!("{addr}/v1/runs/{id}"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if until(&run) {
            return run;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let last: Value = http()
        .get(format!("{addr}/v1/runs/{id}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    panic!("run {id} never reached the state waited for: {last}");
}

/// Step 3's exit: a run started through the API ends in each outcome, its
/// cost exact.
#[tokio::test]
async fn a_run_is_started_followed_and_ended_with_its_exact_cost() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 1.0).await;

    // Done: one reply, its cost, the agent's answer.
    let done = ask_run(&addr, &key, &agent, "Draft a post.").await;
    let run = wait_run(&addr, &key, &done, |r| r["status"] == "ended").await;
    assert_eq!(run["outcome"], "done", "{run}");
    assert_eq!(run["cost_usd"], common::COST);
    assert_eq!(run["answer"], "Here is the draft.");
    assert!(run["session_id"].as_str().unwrap().starts_with('S'));

    // Budget: replies until the run's budget, what was left of the day,
    // is gone; the ledger holds every one exactly once.
    let spend = ask_run(&addr, &key, &agent, "spend everything").await;
    let run = wait_run(&addr, &key, &spend, |r| r["status"] == "ended").await;
    assert_eq!(run["outcome"], "budget_exceeded", "{run}");
    assert_eq!(
        run["budget_usd"], 0.75,
        "the day's $1 less the first run's $0.25"
    );
    assert_eq!(run["cost_usd"], 0.75, "three replies of $0.25");

    // The day's money is now spent: the next run is held before it starts.
    let held: Value = http()
        .post(format!("{addr}/v1/runs"))
        .bearer_auth(&key)
        .json(&json!({ "agent_id": agent, "task": "Draft another." }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(held["outcome"], "blocked");
    assert!(
        held["reason"].as_str().unwrap().contains("has spent its $"),
        "{held}"
    );
    assert_eq!(fake.created(), 2, "a held run starts no session");
}

/// RFC 0039: a run may carry a time limit of its own, which goes to its
/// session in place of its agent's; one out of range is refused; and a
/// session that ran out of time ends its run as `time`.
#[tokio::test]
async fn a_run_has_its_own_time_limit_and_ends_as_time() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let ask = |body: Value| {
        let (addr, key) = (addr.clone(), key.clone());
        async move {
            http()
                .post(format!("{addr}/v1/runs"))
                .bearer_auth(&key)
                .json(&body)
                .send()
                .await
                .unwrap()
        }
    };
    let too_long = ask(json!({ "agent_id": agent, "task": "work", "run_minutes": 241 })).await;
    assert_eq!(too_long.status(), StatusCode::BAD_REQUEST);
    let none = ask(json!({ "agent_id": agent, "task": "work", "run_minutes": 0 })).await;
    assert_eq!(none.status(), StatusCode::BAD_REQUEST);

    let asked: Value = ask(json!({ "agent_id": agent, "task": "overrun it", "run_minutes": 45 }))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(asked["run_minutes"], 45, "{asked}");
    let id = asked["id"].as_str().unwrap();
    let ended = wait_run(&addr, &key, id, |r| r["status"] == "ended").await;
    assert_eq!(
        fake.manifest(ended["session_id"].as_str().unwrap())["duration"],
        "45m"
    );
    assert_eq!(ended["outcome"], "timed_out", "{ended}");
    assert_eq!(ended["reason"], "the run reached its time limit");

    // Without one, the agent's own applies and none is kept on the run.
    let own: Value = ask(json!({ "agent_id": agent, "task": "work" }))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(own["run_minutes"], Value::Null);
    let done = wait_run(&addr, &key, own["id"].as_str().unwrap(), |r| {
        r["status"] == "ended"
    })
    .await;
    assert_eq!(
        fake.manifest(done["session_id"].as_str().unwrap())["duration"],
        "15m"
    );
}

/// RFC 0035: every run is admitted by agent-shift. An agent's runs on two
/// lanes run at once, each in a workspace of its own; a run asked for on a
/// busy lane waits, queued, and starts when the run before it ends.
#[tokio::test]
async fn runs_on_one_lane_take_turns_and_on_two_lanes_run_at_once() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let ask = |task: &'static str, lane: &'static str| {
        let (addr, key, agent) = (addr.clone(), key.clone(), agent.clone());
        async move {
            let r: Value = http()
                .post(format!("{addr}/v1/runs"))
                .bearer_auth(&key)
                .json(&json!({ "agent_id": agent, "task": task, "lane": lane, "priority": 3 }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            assert_eq!(r["lane"], lane, "{r}");
            r["id"].as_str().unwrap().to_string()
        }
    };
    let chat = ask("hang in the chat", "chat:1").await;
    let task = ask("hang on the task", "task:2").await;
    let first = wait_run(&addr, &key, &chat, |r| r["session_id"].is_string()).await;
    let other = wait_run(&addr, &key, &task, |r| r["session_id"].is_string()).await;
    for run in [&first, &other] {
        let session = run["session_id"].as_str().unwrap();
        assert_eq!(
            fake.manifest(session)["workspace"],
            json!({}),
            "a workspace of its own"
        );
    }

    // A second message in the chat waits for the first.
    let next = ask("answer the second message", "chat:1").await;
    tokio::time::sleep(std::time::Duration::from_millis(600)).await;
    let waiting = wait_run(&addr, &key, &next, |_| true).await;
    assert_eq!(waiting["status"], "queued", "{waiting}");
    assert_eq!(fake.created(), 2);

    let stopped = http()
        .post(format!("{addr}/v1/runs/{chat}/stop"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert!(stopped.status().is_success());
    let after = wait_run(&addr, &key, &next, |r| r["status"] == "ended").await;
    assert_eq!(after["outcome"], "done", "{after}");
    // Runs asked for directly are runs, not wakes or shifts of the agent.
    for list in ["wakes", "shifts"] {
        let listed: Value = http()
            .get(format!("{addr}/v1/{list}?agent_id={agent}"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(listed[list], json!([]), "{listed}");
    }
    http()
        .post(format!("{addr}/v1/runs/{task}/stop"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
}

/// A model that takes one run at a time holds its runs to one, each
/// waiting run saying so, while an agent on another model runs beside them
/// (RFC 0036). A project sets limits only on its own keys.
#[tokio::test]
async fn a_profile_held_to_one_queues_its_runs_while_another_runs_beside() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let local = agent_on(&addr, &key, &fake, 5.0).await;
    let get = |path: String| {
        let key = key.clone();
        async move {
            http()
                .get(path)
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap()
        }
    };
    let settings = get(format!("{addr}/v1/agents/{local}")).await;
    let profile = settings["settings"]["profile_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Another agent, on a profile of its own.
    let other_profile: Value = http()
        .post(format!("{addr}/v1/profiles"))
        .bearer_auth(&key)
        .json(&json!({ "name": "Remote", "kind": "compatible", "service_url": fake.url, "key_env": "AW_FAKE_KEY" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let group: Value = http()
        .post(format!("{addr}/v1/groups"))
        .bearer_auth(&key)
        .json(&json!({ "name": "Research" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let member: Value = http()
        .post(format!("{addr}/v1/members"))
        .bearer_auth(&key)
        .json(&json!({ "kind": "agent", "name": "Ada", "group_id": group["id"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let remote = member["id"].as_str().unwrap().to_string();
    let revised = http()
        .put(format!("{addr}/v1/agents/{remote}/settings"))
        .bearer_auth(&key)
        .json(&json!({ "instructions": "Research.", "profile_id": other_profile["id"], "model": "deepseek-chat",
                        "daily_budget_usd": 5.0, "hosts": ["example.com"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);

    // The local model takes one run at a time.
    let set = http()
        .put(format!("{addr}/v1/limits/profile:{profile}"))
        .bearer_auth(&key)
        .json(&json!({ "max_concurrent": 1 }))
        .send()
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    // The field's name before 0.2.0 is an unknown field (RFC 0065).
    let old = http()
        .put(format!("{addr}/v1/limits/profile:{profile}"))
        .bearer_auth(&key)
        .json(&json!({ "places": 1 }))
        .send()
        .await
        .unwrap();
    assert_eq!(old.status(), StatusCode::BAD_REQUEST);
    // Not a key of the project's.
    for other in [
        "profile:00000000-0000-0000-0000-000000000000",
        "machine",
        "project:elsewhere",
    ] {
        let refused = http()
            .put(format!("{addr}/v1/limits/{other}"))
            .bearer_auth(&key)
            .json(&json!({ "max_concurrent": 1 }))
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::BAD_REQUEST, "{other}");
    }

    let ask = |agent: &str, task: &'static str, lane: &'static str| {
        let (addr, key, agent) = (addr.clone(), key.clone(), agent.to_string());
        async move {
            let r: Value = http()
                .post(format!("{addr}/v1/runs"))
                .bearer_auth(&key)
                .json(&json!({ "agent_id": agent, "task": task, "lane": lane }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            r["id"].as_str().unwrap().to_string()
        }
    };
    let first = ask(&local, "hang in the chat", "chat:1").await;
    wait_run(&addr, &key, &first, |r| r["session_id"].is_string()).await;
    let second = ask(&local, "hang on the task", "task:2").await;
    let beside = ask(&remote, "hang on research", "task:3").await;
    wait_run(&addr, &key, &beside, |r| r["session_id"].is_string()).await;
    let waiting = wait_run(&addr, &key, &second, |r| r["waiting_for"].is_string()).await;
    assert_eq!(waiting["status"], "queued", "{waiting}");
    assert_eq!(
        waiting["waiting_for"],
        format!("profile:{profile} 1 of 1"),
        "{waiting}"
    );
    let queued = get(format!("{addr}/v1/runs?status=queued")).await;
    let ids: Vec<&str> = queued["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![second.as_str()], "{queued}");
    let limits = get(format!("{addr}/v1/limits")).await;
    assert_eq!(
        limits["limits"],
        json!([{ "key": format!("profile:{profile}"), "max_concurrent": 1, "running": 1 }]),
        "{limits}"
    );

    // The first ends, and the second takes its place.
    http()
        .post(format!("{addr}/v1/runs/{first}/stop"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    let started = wait_run(&addr, &key, &second, |r| r["session_id"].is_string()).await;
    assert!(started.get("waiting_for").is_none(), "{started}");

    let removed = http()
        .delete(format!("{addr}/v1/limits/profile:{profile}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    assert_eq!(get(format!("{addr}/v1/limits")).await["limits"], json!([]));
    for run in [&second, &beside] {
        http()
            .post(format!("{addr}/v1/runs/{run}/stop"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap();
    }
}

/// Stopping a running run stops its session too; the kill switch does it
/// for every run.
#[tokio::test]
async fn stopping_a_run_revokes_its_session() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;

    let hanging = ask_run(&addr, &key, &agent, "hang around").await;
    wait_run(&addr, &key, &hanging, |r| r["session_id"].is_string()).await;
    let stopped: Value = http()
        .post(format!("{addr}/v1/runs/{hanging}/stop"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stopped["outcome"], "cancelled");
    for _ in 0..250 {
        if fake.revokes() > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(fake.revokes(), 1, "the session was revoked");

    let other = ask_run(&addr, &key, &agent, "hang again").await;
    wait_run(&addr, &key, &other, |r| r["session_id"].is_string()).await;
    http()
        .post(format!("{addr}/v1/holds"))
        .bearer_auth(&key)
        .json(&json!({ "kind": "stop_all" }))
        .send()
        .await
        .unwrap();
    let run = wait_run(&addr, &key, &other, |r| r["status"] == "ended").await;
    assert_eq!(
        (run["outcome"].as_str(), run["reason"].as_str()),
        (Some("cancelled"), Some("the kill switch was set"))
    );
    for _ in 0..250 {
        if fake.revokes() > 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(fake.revokes(), 2);
}

/// A small application with one webhook tool: it takes a call only when
/// its signature is the project's secret's, and answers a draft of the
/// text it was given. Answers its address and how many calls it did.
async fn drafting_app(secret: String) -> (String, Arc<AtomicU64>) {
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    let done = Arc::new(AtomicU64::new(0));
    let counted = done.clone();
    let app = axum::Router::new().route(
        "/draft",
        axum::routing::post(move |headers: HeaderMap, body: axum::body::Bytes| {
            let (secret, counted) = (secret.clone(), counted.clone());
            async move {
                let signature = headers
                    .get(runtime::gateway::SIGNATURE_HEADER)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("");
                let now = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_secs() as i64;
                if !runtime::gateway::verify(&secret, signature, &body, now) {
                    return (axum::http::StatusCode::UNAUTHORIZED, "bad signature").into_response();
                }
                counted.fetch_add(1, Ordering::Relaxed);
                let call: Value = serde_json::from_slice(&body).unwrap();
                let text = call["arguments"]["text"].as_str().unwrap_or("");
                axum::Json(json!({
                    "draft": format!("Draft: {text}"),
                    "run_id": call["run_id"],
                    "sources": call["sources"],
                }))
                .into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("{addr}/draft"), done)
}

/// One MCP message to the gateway, as agent-workspace sends it: to `/mcp`
/// under the tool service's address.
async fn mcp(
    url: &str,
    token: &str,
    session: &str,
    method: &str,
    params: Value,
) -> (StatusCode, Value) {
    let r = http()
        .post(format!("{url}/mcp"))
        .bearer_auth(token)
        .header(runtime::gateway::SESSION_HEADER, session)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }))
        .send()
        .await
        .unwrap();
    let status = r.status();
    (status, r.json().await.unwrap_or(Value::Null))
}

/// Step 4's first exit: an agent calls a webhook tool through the gateway,
/// signed, checked against its tools, the tool's schema and the guardrail
/// policy, whose breaker stops the run.
#[tokio::test]
async fn an_agent_calls_a_webhook_tool_through_the_gateway() {
    let fake = common::Fake::start().await;
    let (addr, key, db_url) = start_on_db().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;

    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let secret = secret["secret"].as_str().unwrap().to_string();
    assert!(secret.starts_with("whs_"));
    let (app, done) = drafting_app(secret).await;

    let no_url = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(&key)
        .json(&json!({ "name": "posts.draft", "kind": "webhook" }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        no_url.status(),
        StatusCode::BAD_REQUEST,
        "a webhook tool needs its url"
    );
    let added = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(&key)
        .json(&json!({
            "name": "posts.draft", "kind": "webhook", "url": app, "description": "Drafts a post.",
            "input_schema": { "type": "object", "properties": { "text": { "type": "string" } },
                              "required": ["text"], "additionalProperties": false },
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(
            &json!({ "instructions": "Draft posts.", "profile_id": profile, "model": "qwen2.5:7b",
                        "effort": "low", "daily_budget_usd": 5.0, "tools": ["posts.draft"] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);
    // Two drafts a run; the second refusal stops the run.
    let policy = http()
        .put(format!("{addr}/v1/policy"))
        .bearer_auth(&key)
        .json(&json!({ "rules": [{ "kind": "max_calls", "id": "two-drafts", "tool": "posts.draft",
                                    "per_run": 2, "message": "Two drafts a run.", "stop_after": 2 }] }))
        .send()
        .await
        .unwrap();
    assert_eq!(policy.status(), StatusCode::OK);

    let run = ask_run(&addr, &key, &agent, "hang around").await;
    let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
    let session = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session);
    // The agent's effort goes to agent-workspace, whose gateway decides
    // which models take it.
    assert_eq!(manifest["agent"]["effort"], "low");
    let service = &manifest["tools"]["services"][0];
    assert_eq!(service["name"], "project");
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    assert_eq!(url, format!("{addr}/v1/tools"), "agent-workspace adds /mcp");
    assert!(token.starts_with("ft_"));

    // Only the run's own token, from its own session.
    assert_eq!(
        mcp(url, "ft_nope", session, "ping", json!({})).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        mcp(url, token, "S9999", "ping", json!({})).await.0,
        StatusCode::UNAUTHORIZED
    );

    let (status, init) = mcp(
        url,
        token,
        session,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    let (_, listed) = mcp(url, token, session, "tools/list", json!({})).await;
    let tools = listed["result"]["tools"].as_array().unwrap();
    // Its webhook tool alone: on pi its subagents are off (RFC 0067).
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "posts.draft");
    assert_eq!(tools[0]["inputSchema"]["required"], json!(["text"]));

    let draft = |text: &str| json!({ "name": "posts.draft", "arguments": { "text": text } });
    let (_, first) = mcp(url, token, session, "tools/call", draft("Release notes")).await;
    assert_eq!(
        first["result"]["structuredContent"]["draft"], "Draft: Release notes",
        "{first}"
    );
    assert_eq!(
        first["result"]["structuredContent"]["sources"],
        json!([]),
        "the webhook is given the sources the guardrails matched: none here"
    );
    assert_eq!(first["result"]["structuredContent"]["run_id"], run.as_str());

    // Refused before anything runs, and not counted by the guardrails.
    let (_, unfit) = mcp(
        url,
        token,
        session,
        "tools/call",
        json!({ "name": "posts.draft", "arguments": {} }),
    )
    .await;
    assert_eq!(unfit["result"]["isError"], true);
    assert!(
        unfit["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("text is missing")
    );
    let (_, other) = mcp(
        url,
        token,
        session,
        "tools/call",
        json!({ "name": "posts.publish" }),
    )
    .await;
    assert!(
        other["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("may not use the tool posts.publish")
    );

    let (_, second) = mcp(url, token, session, "tools/call", draft("Again")).await;
    assert_eq!(
        second["result"]["structuredContent"]["draft"],
        "Draft: Again"
    );
    let (_, third) = mcp(url, token, session, "tools/call", draft("Once more")).await;
    assert_eq!(
        third["result"]["content"][0]["text"], "Two drafts a run.",
        "{third}"
    );
    assert_eq!(
        done.load(Ordering::Relaxed),
        2,
        "refused calls never reach the application"
    );
    let (_, fourth) = mcp(url, token, session, "tools/call", draft("And more")).await;
    assert!(
        fourth["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .ends_with("This run is now stopped.")
    );

    let ended = wait_run(&addr, &key, &run, |r| r["status"] == "ended").await;
    assert_eq!(ended["outcome"], "guardrail", "{ended}");
    assert_eq!(ended["reason"], "a guardrail stopped it: two-drafts");
    for _ in 0..250 {
        if fake.revokes() > 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(fake.revokes(), 1, "its session was stopped");
    assert_eq!(
        mcp(url, token, session, "ping", json!({})).await.0,
        StatusCode::UNAUTHORIZED,
        "the token ends with its run"
    );

    let events: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let events = events["events"].as_array().unwrap();
    let calls: Vec<&Value> = events
        .iter()
        .filter(|e| e["action"] == "tool.called")
        .collect();
    assert_eq!(calls.len(), 6, "every call, allowed or not");
    assert!(calls.iter().all(|e| e["actor"]["kind"] == "agent"));
    // The chain names each call's arguments by their digest, and a call's
    // recorded arguments give the same digest again (RFC 0026).
    assert!(
        calls.iter().all(|e| e["data"]["arguments_sha256"]
            .as_str()
            .is_some_and(|d| d.len() == 64)),
        "{calls:?}"
    );
    let db = connect(&db_url).await;
    let recorded = db
        .query(
            "SELECT tool, encode(sha256(convert_to(arguments::text, 'UTF8')), 'hex')
             FROM agent_runtime.tool_calls WHERE run_id::text = $1",
            &[&run],
        )
        .await
        .unwrap();
    assert!(!recorded.is_empty());
    for row in &recorded {
        let (tool, digest): (String, String) = (row.get(0), row.get(1));
        assert!(
            calls.iter().any(|e| e["data"]["tool"] == tool.as_str()
                && e["data"]["arguments_sha256"] == digest.as_str()),
            "{tool} {digest} is not in the chain"
        );
    }
    for action in ["policy.set", "webhook_secret.made", "run.guardrail"] {
        assert!(events.iter().any(|e| e["action"] == action), "{action}");
    }
    assert!(
        !serde_json::to_string(events)
            .unwrap()
            .contains("Release notes"),
        "arguments are never in the audit chain"
    );
}

/// A person invited with the key, with a passkey registered on `device`:
/// their id.
async fn person_with_passkey(
    addr: &str,
    key: &str,
    name: &str,
    device: &mut webauthn_authenticator_rs::WebauthnAuthenticator<
        webauthn_authenticator_rs::softpasskey::SoftPasskey,
    >,
) -> String {
    let invited: Value = http()
        .post(format!("{addr}/v1/people"))
        .bearer_auth(key)
        .json(&json!({ "name": name }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let started: Value = http()
        .post(format!("{addr}/v1/passkeys/register/start"))
        .json(&json!({ "invite": invited["invite"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let options = serde_json::from_value(started["options"].clone()).unwrap();
    let credential = device
        .do_registration(url::Url::parse(ORIGIN).unwrap(), options)
        .unwrap();
    let registered = http()
        .post(format!("{addr}/v1/passkeys/register/finish"))
        .json(&json!({ "ceremony": started["ceremony"], "credential": credential }))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), StatusCode::CREATED);
    invited["person"]["id"].as_str().unwrap().to_string()
}

/// RFC 0066 step 1: a command the agent is about to run is decided by the
/// project's command rules, then agent-guard's defaults, and recorded as a
/// call of `shell`; after outside content, one that would run waits.
#[tokio::test]
async fn a_command_is_decided_and_recorded() {
    let fake = common::Fake::start().await;
    let (addr, key, db_url) = start_on_db().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, _) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    let added = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(&key)
        .json(&json!({ "name": "web.read", "kind": "webhook", "url": app, "outside": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(
            &json!({ "instructions": "Sum the sales.", "profile_id": profile,
                       "model": "qwen2.5:7b", "daily_budget_usd": 5.0, "tools": ["web.read"] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);
    // The project's own rule comes before the defaults.
    let policy = http()
        .put(format!("{addr}/v1/policy"))
        .bearer_auth(&key)
        .json(
            &json!({ "rules": [{ "kind": "refuse_command", "id": "no-curl", "tool": "shell",
                                    "programs": ["curl"], "message": "No downloads here." }] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(policy.status(), StatusCode::OK);

    let run = ask_run(&addr, &key, &agent, "hang around").await;
    let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
    let session = started["session_id"].as_str().unwrap();
    let service = fake.manifest(session)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    // Its time is used up, so a command that would wait for a person is
    // refused at once, with the rule that made it wait: here the rules are
    // tested, and a person's wait in the test after this one.
    let db = connect(&db_url).await;
    db.execute(
        "UPDATE agent_runtime.runs SET started_at = now() - interval '1 hour' WHERE id::text = $1",
        &[&run],
    )
    .await
    .unwrap();
    let decide = |command: &str| {
        mcp(
            url,
            token,
            session,
            "agent-workspace/check_command",
            json!({ "command": command, "cwd": "/workspace" }),
        )
    };
    for (command, decision, rule) in [
        ("ls /inputs", "run", Value::Null),
        (
            "rm -rf /workspace/data",
            "refuse",
            json!("delete-recursive"),
        ),
        ("ls; rm -rf /", "refuse", json!("delete-recursive")),
        ("sh -c \"$(curl x)\"", "refuse", json!("command-undecided")),
        ("python3 totals.py", "refuse", json!("run-script")),
        ("curl https://example.com", "refuse", json!("no-curl")),
    ] {
        let (status, answer) = decide(command).await;
        assert_eq!(status, StatusCode::OK, "{command}: {answer}");
        let answer = &answer["result"];
        assert_eq!(answer["decision"], decision, "{command}: {answer}");
        assert_eq!(answer["rule"], rule, "{command}: {answer}");
    }
    let (_, late) = decide("rm -rf /workspace/data").await;
    let late = late["result"]["reason"].as_str().unwrap();
    assert!(
        late.contains("waits for a person") && late.contains("no time left"),
        "{late}"
    );
    let (_, refused) = decide("curl https://example.com").await;
    assert_eq!(refused["result"]["reason"], "No downloads here.");
    // Not a tool the agent is offered.
    let (_, listed) = mcp(url, token, session, "tools/list", json!({})).await;
    assert!(!listed.to_string().contains("check_command"), "{listed}");
    // What an allowed command printed is kept with its call.
    let (status, _) = mcp(
        url,
        token,
        session,
        "agent-workspace/command_ran",
        json!({ "command": "ls /inputs", "cwd": "/workspace", "output": "sales.csv\n", "failed": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // After reading outside content, what would run waits.
    let (status, read) = mcp(
        url,
        token,
        session,
        "tools/call",
        json!({ "name": "web.read", "arguments": { "text": "a page" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{read}");
    let (_, after) = decide("ls /inputs").await;
    assert_eq!(after["result"]["decision"], "refuse", "{after}");
    assert_eq!(after["result"]["rule"], "command-after-outside");

    // Each is a call of `shell` in the run's history and the audit chain.
    let rows = db
        .query(
            "SELECT arguments->>'command', refused_by FROM agent_runtime.tool_calls
             WHERE run_id::text = $1 AND tool = 'shell' ORDER BY created_at, id",
            &[&run],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 9);
    assert_eq!(rows[0].get::<_, String>(0), "ls /inputs");
    assert_eq!(rows[0].get::<_, Option<String>>(1), None, "it ran");
    let printed: Value = db
        .query_one(
            "SELECT result FROM agent_runtime.tool_calls
             WHERE run_id::text = $1 AND tool = 'shell' ORDER BY created_at, id LIMIT 1",
            &[&run],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(
        printed,
        json!({ "decision": "run", "output": "sales.csv\n", "failed": false })
    );
    assert_eq!(
        rows[1].get::<_, Option<String>>(1).as_deref(),
        Some("delete-recursive")
    );
    let events: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let shell: Vec<&Value> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "tool.called" && e["data"]["tool"] == "shell")
        .collect();
    assert_eq!(shell.len(), 9);
    assert!(
        shell
            .iter()
            .any(|e| e["data"]["decision"] == "denied" && e["data"]["rule"] == "delete-recursive")
    );

    // The run's page reads them back, each with what decided it.
    let listed: Value = http()
        .get(format!("{addr}/v1/runs/{run}/commands"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let commands = listed["commands"].as_array().unwrap();
    assert_eq!(commands.len(), 9, "{listed:#}");
    assert_eq!(commands[0]["command"], "ls /inputs");
    assert_eq!(commands[0]["decision"], "run");
    assert_eq!(commands[0]["decided_by"], "rules");
    assert_eq!(commands[0]["output"], "sales.csv\n");
    assert_eq!(commands[0]["failed"], false);
    assert_eq!(commands[1]["decision"], "refuse", "{:#}", commands[1]);
    assert_eq!(commands[1]["rule"], "delete-recursive");
    // The rules they were decided by: the defaults, marked.
    let rules: Value = http()
        .get(format!("{addr}/v1/policy/commands"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rules = rules["rules"].as_array().unwrap();
    assert!(
        rules.iter().any(|r| r["id"] == "delete-recursive"
            && r["kind"] == "wait_command"
            && r["default"] == true),
        "{rules:?}"
    );

    // An agent whose built-in tools are guarded: only on Claude Code,
    // OpenCode or Kodelet, and its session is given the gateway and the
    // check, with no tools.
    let settings = |harness: &str| {
        json!({ "instructions": "Sum the sales.", "profile_id": profile, "model": "qwen2.5:7b",
                "daily_budget_usd": 5.0, "tools": [], "harness": harness, "builtins": "guarded" })
    };
    let on_pi = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(&settings("pi"))
        .send()
        .await
        .unwrap();
    assert_eq!(on_pi.status(), StatusCode::BAD_REQUEST);
    assert!(
        on_pi
            .text()
            .await
            .unwrap()
            .contains("claude-code, opencode, kodelet")
    );
    for harness in ["opencode", "kodelet"] {
        let on = http()
            .put(format!("{addr}/v1/agents/{agent}/settings"))
            .bearer_auth(&key)
            .json(&settings(harness))
            .send()
            .await
            .unwrap();
        assert_eq!(on.status(), StatusCode::OK, "{harness}");
    }
    let on_claude = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(&settings("claude-code"))
        .send()
        .await
        .unwrap();
    assert_eq!(on_claude.status(), StatusCode::OK);
    let guarded = ask_run(&addr, &key, &agent, "sum the sales").await;
    let started = wait_run(&addr, &key, &guarded, |r| r["session_id"].is_string()).await;
    let manifest = fake.manifest(started["session_id"].as_str().unwrap());
    assert_eq!(
        manifest["agent"]["commands"]["check"], "project",
        "{manifest}"
    );
    assert_eq!(manifest["tools"]["services"][0]["name"], "project");
    assert_eq!(manifest["agent"]["builtins"], "shell", "{manifest}");
    // With no setting, its subagents are Claude Code's own (RFC 0067
    // step 4).
    assert_eq!(manifest["agent"]["subagents"], "harness", "{manifest}");

    // Step 5: with no level, an agent on Claude Code is guarded; `files`
    // and `none` reach agent-workspace as they are, with no check; pi
    // takes only `shell`.
    let level = |harness: &str, builtins: Option<&str>| {
        let mut s = settings(harness);
        match builtins {
            Some(b) => s["builtins"] = json!(b),
            None => {
                s.as_object_mut().unwrap().remove("builtins");
            }
        }
        s
    };
    let put = |body: Value| {
        let (addr, key, agent) = (addr.clone(), key.clone(), agent.clone());
        async move {
            http()
                .put(format!("{addr}/v1/agents/{agent}/settings"))
                .bearer_auth(&key)
                .json(&body)
                .send()
                .await
                .unwrap()
        }
    };
    for (harness, builtins, status) in [
        ("pi", "files", StatusCode::BAD_REQUEST),
        ("pi", "none", StatusCode::BAD_REQUEST),
        ("pi", "shell", StatusCode::OK),
        ("claude-code", "sometimes", StatusCode::BAD_REQUEST),
    ] {
        assert_eq!(
            put(level(harness, Some(builtins))).await.status(),
            status,
            "{harness} {builtins}"
        );
    }
    for (builtins, sent, checked) in [
        (None, "shell", true),
        (Some("files"), "files", false),
        (Some("none"), "none", false),
        (Some("shell"), "shell", false),
    ] {
        assert_eq!(
            put(level("claude-code", builtins)).await.status(),
            StatusCode::OK
        );
        // Each its own task: the same task is the same request, and the
        // same run.
        let task = format!("sum the sales, {builtins:?}");
        let run = ask_run(&addr, &key, &agent, &task).await;
        let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
        let manifest = fake.manifest(started["session_id"].as_str().unwrap());
        assert_eq!(
            manifest["agent"]["builtins"], sent,
            "{builtins:?} {manifest}"
        );
        assert_eq!(
            manifest["agent"]["commands"]["check"].is_string(),
            checked,
            "{builtins:?} {manifest}"
        );
    }
}

/// RFC 0066 step 3: a command that waits is held for a person. The people
/// who may decide it are told at once; approved, it runs and what it
/// printed is kept; declined, or not decided in time, it is refused with
/// why it waited and how the wait ended.
#[tokio::test]
async fn a_waiting_command_is_held_for_a_person() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let fake = common::Fake::start().await;
    let (addr, key, db_url) = start_on_db().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let guarded = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(
            &json!({ "instructions": "Tidy the workspace.", "profile_id": profile,
                        "model": "qwen2.5:7b", "daily_budget_usd": 5.0,
                        "harness": "claude-code", "builtins": "guarded" }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(guarded.status(), StatusCode::OK);
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let rosa = person_with_passkey(&addr, &key, "Rosa", &mut device).await;
    let run = ask_run(&addr, &key, &agent, "hang around").await;
    let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
    let session = started["session_id"].as_str().unwrap().to_string();
    let service = fake.manifest(&session)["tools"]["services"][0].clone();
    let url = service["url"].as_str().unwrap().to_string();
    let token = service["token"].as_str().unwrap().to_string();
    // The hook's call, held until the wait ends, in a task of its own.
    let check = |command: &str| {
        let (url, token, session) = (url.clone(), token.clone(), session.clone());
        let params = json!({ "command": command, "cwd": "/workspace",
                             "scripts": [{ "path": "/workspace/tidy.sh", "text": "rm -rf data\n" }] });
        tokio::spawn(async move {
            mcp(
                &url,
                &token,
                &session,
                "agent-workspace/check_command",
                params,
            )
            .await
        })
    };
    let pending = || async {
        for _ in 0..100 {
            let listed: Value = http()
                .get(format!("{addr}/v1/approvals?status=pending"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            if let Some(id) = listed["approvals"][0]["id"].as_str() {
                return (id.to_string(), listed["approvals"][0].clone());
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        panic!("no approval waits");
    };
    // Rosa's passkey signs each decision; the device is handed back.
    let decide = |proposal: String,
                  decision: &'static str,
                  mut device: WebauthnAuthenticator<SoftPasskey>| {
        let (addr, key, rosa) = (addr.clone(), key.clone(), rosa.clone());
        async move {
            let signed =
                passkey_decision(&addr, &key, &proposal, &rosa, decision, &mut device).await;
            let decided = http()
                .post(format!("{addr}/v1/approvals/{proposal}/decide/finish"))
                .bearer_auth(&key)
                .json(&signed)
                .send()
                .await
                .unwrap();
            assert_eq!(decided.status(), StatusCode::OK);
            (decided.json::<Value>().await.unwrap(), device)
        }
    };
    let db = connect(&db_url).await;

    // Approved: it runs, and what it printed is kept with its call.
    let held = check("rm -rf /workspace/data");
    let (proposal, shown) = pending().await;
    assert_eq!(shown["tool"], "shell");
    assert_eq!(shown["arguments"]["command"], "rm -rf /workspace/data");
    // The person reads the script and why it waits.
    assert_eq!(shown["arguments"]["scripts"][0]["text"], "rm -rf data\n");
    assert_eq!(shown["arguments"]["rule"], "delete-recursive");
    assert!(shown["arguments"]["reason"].is_string(), "{shown}");
    let told: i64 = db
        .query_one(
            "SELECT count(*) FROM agent_herald.notices WHERE key = $1 AND severity = 'urgent'",
            &[&format!("approval:{proposal}")],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(told, 1, "Rosa is told at once");
    assert!(!held.is_finished(), "the hook waits");
    let (decided, back) = decide(proposal.clone(), "approve", device).await;
    device = back;
    assert_eq!(decided["status"], "approved", "{decided}");
    let (status, answer) = held.await.unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["result"]["decision"], "run", "{answer}");
    let (status, _) = mcp(
        &url,
        &token,
        &session,
        "agent-workspace/command_ran",
        json!({ "command": "rm -rf /workspace/data", "cwd": "/workspace", "output": "", "failed": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let row = db
        .query_one(
            "SELECT refused_by, result FROM agent_runtime.tool_calls
             WHERE run_id::text = $1 AND tool = 'shell' ORDER BY created_at, id LIMIT 1",
            &[&run],
        )
        .await
        .unwrap();
    assert_eq!(row.get::<_, Option<String>>(0), None, "it ran");
    assert_eq!(row.get::<_, Value>(1)["output"], "");
    let cleared: Option<chrono::DateTime<chrono::Utc>> = db
        .query_one(
            "SELECT acknowledged_at FROM agent_herald.notices WHERE key = $1",
            &[&format!("approval:{proposal}")],
        )
        .await
        .unwrap()
        .get(0);
    assert!(cleared.is_some(), "the notice is cleared once decided");

    // Declined: refused, with why it waited.
    let held = check("git push");
    let (proposal, _) = pending().await;
    let (decided, _) = decide(proposal, "decline", device).await;
    assert_eq!(decided["status"], "declined");
    let (_, answer) = held.await.unwrap();
    assert_eq!(answer["result"]["decision"], "refuse", "{answer}");
    let why = answer["result"]["reason"].as_str().unwrap();
    assert!(
        why.contains("git push") && why.contains("declined"),
        "{why}"
    );
    // The run's page: each decided by a person; the history keeps the
    // script's digest, never its text.
    let listed: Value = http()
        .get(format!("{addr}/v1/runs/{run}/commands"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let c = &listed["commands"];
    assert_eq!(c[0]["decided_by"], "person", "{listed:#}");
    assert_eq!(
        (c[0]["decision"].clone(), c[0]["approval"].clone()),
        (json!("run"), json!("approved"))
    );
    assert_eq!(
        (c[1]["decision"].clone(), c[1]["approval"].clone()),
        (json!("refuse"), json!("declined"))
    );
    assert_eq!(c[0]["scripts"][0]["sha256"].as_str().unwrap().len(), 64);
    assert!(!listed.to_string().contains("rm -rf data"), "{listed}");

    // Not decided in time: the run has three seconds left, so it waits
    // three seconds, and its approval ends expired.
    db.execute(
        "UPDATE agent_runtime.runs SET started_at = now() - interval '15 minutes' + interval '3 seconds'
         WHERE id::text = $1",
        &[&run],
    )
    .await
    .unwrap();
    let asked = std::time::Instant::now();
    let held = check("rm -rf /workspace/out");
    let (proposal, _) = pending().await;
    let (_, answer) = held.await.unwrap();
    assert!(asked.elapsed() < std::time::Duration::from_secs(10));
    assert_eq!(answer["result"]["decision"], "refuse", "{answer}");
    let why = answer["result"]["reason"].as_str().unwrap();
    assert!(why.contains("no one decided in time"), "{why}");
    let kept: Value = db
        .query_one(
            "SELECT result FROM agent_runtime.tool_calls
             WHERE run_id::text = $1 AND tool = 'shell' ORDER BY created_at DESC, id DESC LIMIT 1",
            &[&run],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(kept["status"], "expired", "{kept}");
    let ended: String = db
        .query_one(
            "SELECT status FROM agent_runtime.proposals WHERE id::text = $1",
            &[&proposal],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(ended, "expired");
}

/// A judge as the broker reaches it through OpenAI's chat completions: a
/// call with the right key is answered `risky` when the prompt holds
/// `rm -rf` and `safe` otherwise; any other is 401. The model
/// `picky-judge` refuses `reasoning_effort` with 400, as a provider that
/// does not know it may. Answers its address, how many it judged, and the
/// `reasoning_effort` of each call, `null` when absent.
async fn fake_judge() -> (String, Arc<AtomicU64>, Arc<std::sync::Mutex<Vec<Value>>>) {
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    let judged = Arc::new(AtomicU64::new(0));
    let efforts = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (counted, seen) = (judged.clone(), efforts.clone());
    let app = axum::Router::new().route(
        "/v1/chat/completions",
        axum::routing::post(move |headers: HeaderMap, body: axum::Json<Value>| {
            let (counted, seen) = (counted.clone(), seen.clone());
            async move {
                let auth = headers.get("authorization").and_then(|v| v.to_str().ok());
                if auth != Some(&format!("Bearer {JUDGE_KEY}")) {
                    return axum::http::StatusCode::UNAUTHORIZED.into_response();
                }
                seen.lock().unwrap().push(body["reasoning_effort"].clone());
                if body["model"] == "picky-judge" && body.get("reasoning_effort").is_some() {
                    return axum::http::StatusCode::BAD_REQUEST.into_response();
                }
                counted.fetch_add(1, Ordering::Relaxed);
                let asked = body["messages"][1]["content"].as_str().unwrap_or_default();
                let verdict = if asked.contains("rm -rf") {
                    json!({ "verdict": "risky", "reason": "it deletes the workspace" })
                } else {
                    json!({ "verdict": "safe", "reason": "it sums a CSV file" })
                };
                axum::Json(json!({ "choices": [{ "message": {
                    "role": "assistant", "content": format!("```json\n{verdict}\n```"),
                } }] }))
                .into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}/v1", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, judged, efforts)
}

const JUDGE_KEY: &str = "judge-test-key-1";

/// RFC 0066 step 4: a command a rule leaves to a judge is put to the
/// project's judge, through the broker with the judge's key. `safe` runs;
/// `risky` waits for a person with the judge's reason; a verdict is kept,
/// so the same script is not judged twice; a judge that cannot be reached
/// leaves it to a person. Only a person sets where the judge is.
#[tokio::test]
async fn a_judge_decides_what_the_rules_leave_to_it() {
    let s = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let (judge_url, judged, efforts) = fake_judge().await;
    let fake = common::Fake::start().await;
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let guarded = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(key)
        .json(
            &json!({ "instructions": "Sum the sales.", "profile_id": profile,
                        "model": "qwen2.5:7b", "daily_budget_usd": 5.0,
                        "harness": "claude-code", "builtins": "guarded" }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(guarded.status(), StatusCode::OK);

    // Where the judge is, and so where its key goes, is a person's.
    let settings = json!({ "way": "openai", "url": judge_url, "model": "small-judge" });
    let by_key = http()
        .put(format!("{addr}/v1/connectors/judge/settings"))
        .bearer_auth(key)
        .json(&settings)
        .send()
        .await
        .unwrap();
    assert_eq!(by_key.status(), StatusCode::FORBIDDEN);
    let wrong = http()
        .put(format!("{addr}/v1/connectors/judge/settings"))
        .bearer_auth(&session)
        .json(&json!({ "way": "telepathy", "url": judge_url }))
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::BAD_REQUEST);
    for (path, body) in [
        ("settings", settings.clone()),
        ("secrets/api_key", json!({ "value": JUDGE_KEY })),
    ] {
        let put = http()
            .put(format!("{addr}/v1/connectors/judge/{path}"))
            .bearer_auth(&session)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert!(put.status().is_success(), "{path}: {}", put.status());
    }

    // The stand-in agent-workspace keeps this task's session open.
    let run = ask_run(addr, key, &agent, "hang around").await;
    let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = started["session_id"].as_str().unwrap();
    let service = fake.manifest(session_id)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let check = |command: &str, script: &str| {
        mcp(
            url,
            token,
            session_id,
            "agent-workspace/check_command",
            json!({ "command": command, "cwd": "/workspace",
                    "scripts": [{ "path": "/workspace/job.py", "text": script }] }),
        )
    };
    let sums =
        "import csv\nprint(sum(float(r['total']) for r in csv.DictReader(open('sales.csv'))))\n";
    let (status, first) = check("python3 job.py", sums).await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first["result"]["decision"], "run", "{first:#}");
    assert_eq!(first["result"]["judge"]["verdict"], "safe");
    let (_, again) = check("python3 job.py", sums).await;
    assert_eq!(again["result"]["decision"], "run");
    assert_eq!(
        judged.load(Ordering::Relaxed),
        1,
        "the same script is judged once"
    );
    // Its thinking is off unless the project sets it on.
    assert_eq!(*efforts.lock().unwrap(), [json!("none")]);

    // What would wait is refused at once from here: the run's time is up.
    let db = connect(&s.url).await;
    db.execute(
        "UPDATE agent_runtime.runs SET started_at = now() - interval '1 hour' WHERE id::text = $1",
        &[&run],
    )
    .await
    .unwrap();
    let (_, risky) = check(
        "python3 job.py",
        "import os\nos.system('rm -rf /workspace')\n",
    )
    .await;
    assert_eq!(risky["result"]["decision"], "refuse", "{risky}");
    assert_eq!(risky["result"]["judge"]["verdict"], "risky");
    let why = risky["result"]["reason"].as_str().unwrap();
    assert!(
        why.contains("the judge answered risky") && why.contains("deletes"),
        "{why}"
    );
    // Deleting is never a judge's: no judge is asked.
    let (_, delete) = check("rm -rf /workspace/data", "").await;
    assert_eq!(delete["result"]["rule"], "delete-recursive");
    assert!(delete["result"]["judge"].is_null(), "{delete}");
    assert_eq!(judged.load(Ordering::Relaxed), 2);

    // A judge that refuses the field is asked again without it; one set
    // to think is never sent it.
    for (thinking, model, sent) in [
        ("off", "picky-judge", vec![json!("none"), Value::Null]),
        ("on", "small-judge", vec![Value::Null]),
    ] {
        let set = http()
            .put(format!("{addr}/v1/connectors/judge/settings"))
            .bearer_auth(&session)
            .json(
                &json!({ "way": "openai", "url": judge_url, "model": model, "thinking": thinking }),
            )
            .send()
            .await
            .unwrap();
        assert!(set.status().is_success(), "{}", set.status());
        efforts.lock().unwrap().clear();
        let (_, verdict) = check("python3 job.py", &format!("{sums}# {thinking}\n")).await;
        assert_eq!(verdict["result"]["judge"]["verdict"], "safe", "{verdict}");
        assert_eq!(*efforts.lock().unwrap(), sent, "thinking {thinking}");
    }
    let bad = http()
        .put(format!("{addr}/v1/connectors/judge/settings"))
        .bearer_auth(&session)
        .json(&json!({ "way": "openai", "url": judge_url, "model": "m", "thinking": "a lot" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    // A judge that cannot be reached leaves it to a person.
    let gone = http()
        .put(format!("{addr}/v1/connectors/judge/settings"))
        .bearer_auth(&session)
        .json(&json!({ "way": "openai", "url": "http://127.0.0.1:9/v1", "model": "small-judge" }))
        .send()
        .await
        .unwrap();
    assert!(gone.status().is_success());
    let (_, unreached) = check("python3 job.py", sums).await;
    let why = unreached["result"]["reason"].as_str().unwrap();
    assert!(why.contains("could not decide"), "{why}");

    // Empty settings are no judge: a person decides.
    let none = http()
        .put(format!("{addr}/v1/connectors/judge/settings"))
        .bearer_auth(&session)
        .json(&json!({}))
        .send()
        .await
        .unwrap();
    assert!(none.status().is_success(), "{}", none.status());
    let (_, unjudged) = check("python3 job.py", sums).await;
    let why = unjudged["result"]["reason"].as_str().unwrap();
    assert!(why.contains("this project has none"), "{why}");

    // The record keeps what the judge answered and the script's digest,
    // never its text.
    let kept: Value = db
        .query_one(
            "SELECT arguments FROM agent_runtime.tool_calls
             WHERE run_id::text = $1 AND tool = 'shell' ORDER BY created_at, id LIMIT 1",
            &[&run],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(kept["judge"]["verdict"], "safe", "{kept}");
    assert_eq!(kept["scripts"][0]["sha256"].as_str().unwrap().len(), 64);
    assert!(!kept.to_string().contains("DictReader"));
}

/// RFC 0050: a run that read outside content sends nothing. Its call of
/// a sending tool is refused, whatever the agent; a run that read nothing
/// sends; one whose earlier content was untrusted sends only through a
/// person's approval, the proposal marked untrusted.
#[tokio::test]
async fn a_run_that_read_outside_content_sends_nothing() {
    let fake = common::Fake::start().await;
    let (addr, key, db) = start_on_db().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, done) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    for tool in [
        json!({ "name": "web.read", "kind": "webhook", "url": app, "outside": true }),
        json!({ "name": "posts.send", "kind": "webhook", "url": app, "sends": true }),
        json!({ "name": "posts.publish", "kind": "webhook", "url": app, "sends": true,
                "needs_approval": true }),
    ] {
        let added = http()
            .post(format!("{addr}/v1/tools"))
            .bearer_auth(&key)
            .json(&tool)
            .send()
            .await
            .unwrap();
        assert_eq!(added.status(), StatusCode::CREATED);
    }
    let listed: Value = http()
        .get(format!("{addr}/v1/tools"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let sends = listed["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "posts.send")
        .unwrap()["sends"]
        .clone();
    assert_eq!(sends, true, "{listed}");
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(
            &json!({ "instructions": "Read and send.", "profile_id": profile, "model": "qwen2.5:7b",
                        "daily_budget_usd": 5.0, "tools": ["web.read", "posts.send", "posts.publish"] }),
        )
        .send()
        .await
        .unwrap();
    // A run's MCP call of `name`, the run asked for with `task`.
    let start = |task: &'static str| {
        let (addr, key, agent) = (addr.clone(), key.clone(), agent.clone());
        let fake = &fake;
        async move {
            let run = ask_run(&addr, &key, &agent, task).await;
            let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
            let session = started["session_id"].as_str().unwrap().to_string();
            let service = fake.manifest(&session)["tools"]["services"][0].clone();
            (
                run,
                service["url"].as_str().unwrap().to_string(),
                service["token"].as_str().unwrap().to_string(),
                session,
            )
        }
    };
    let call = |url: String, token: String, session: String, name: &'static str| async move {
        mcp(
            &url,
            &token,
            &session,
            "tools/call",
            json!({ "name": name, "arguments": { "text": "Launch day" } }),
        )
        .await
        .1
    };

    // Read, then send: the send is refused and not done.
    let (_, url, token, session) = start("hang around, reading").await;
    call(url.clone(), token.clone(), session.clone(), "web.read").await;
    let refused = call(url, token, session, "posts.send").await;
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert!(
        refused["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("read outside content, so it may not send with posts.send"),
        "{refused}"
    );
    assert_eq!(done.load(Ordering::Relaxed), 1, "only the read was done");
    // A sending tool that waits for a person still may: the proposal is
    // marked untrusted, and the person's yes is the check.
    let (_, url, token, session) = start("hang around, reading for a post").await;
    call(url.clone(), token.clone(), session.clone(), "web.read").await;
    let proposed = call(url, token, session, "posts.publish").await;
    assert_eq!(
        proposed["result"]["structuredContent"]["status"], "pending",
        "{proposed}"
    );
    assert_eq!(done.load(Ordering::Relaxed), 2, "the second read alone");
    let listed: Value = http()
        .get(format!("{addr}/v1/approvals?status=pending"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["approvals"][0]["untrusted"], true, "{listed}");

    // A run that read nothing sends.
    let (_, url, token, session) = start("hang around, sending").await;
    let sent = call(url, token, session, "posts.send").await;
    assert_ne!(sent["result"]["isError"], true, "{sent}");
    assert_eq!(done.load(Ordering::Relaxed), 3, "the send was done");

    // A run whose earlier content was untrusted waits for a person.
    let (run, url, token, session) = start("hang around, remembering").await;
    connect(&db)
        .await
        .execute(
            "UPDATE agent_runtime.runs SET memory_untrusted = true WHERE id::text = $1",
            &[&run],
        )
        .await
        .unwrap();
    let waiting = call(url, token, session, "posts.send").await;
    assert_eq!(
        waiting["result"]["structuredContent"]["status"], "pending",
        "{waiting}"
    );
    assert_eq!(done.load(Ordering::Relaxed), 3, "not done before a yes");
    let listed: Value = http()
        .get(format!("{addr}/v1/approvals?status=pending"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["approvals"][0]["untrusted"], true, "{listed}");
}

/// Starts deciding a proposal, relayed by the key, and has the person's
/// passkey sign it: the finishing request's body.
async fn passkey_decision(
    addr: &str,
    key: &str,
    proposal: &str,
    person: &str,
    decision: &str,
    device: &mut webauthn_authenticator_rs::WebauthnAuthenticator<
        webauthn_authenticator_rs::softpasskey::SoftPasskey,
    >,
) -> Value {
    let started = http()
        .post(format!("{addr}/v1/approvals/{proposal}/decide/start"))
        .bearer_auth(key)
        .json(&json!({ "person_id": person, "decision": decision }))
        .send()
        .await
        .unwrap();
    assert_eq!(started.status(), StatusCode::OK);
    let started: Value = started.json().await.unwrap();
    let options = serde_json::from_value(started["options"].clone()).unwrap();
    let assertion = device
        .do_authentication(url::Url::parse(ORIGIN).unwrap(), options)
        .unwrap();
    json!({ "ceremony": started["ceremony"], "credential": assertion, "decision": decision })
}

/// Step 4's second exit: a call of a tool that needs approval waits as a
/// proposal; only a person's passkey decides it, for that proposal and
/// that decision alone; an approved one is done, and one left waiting
/// expires.
#[tokio::test]
async fn a_proposal_is_decided_only_with_a_persons_passkey() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;

    let fake = common::Fake::start().await;
    let (addr, key, db) = start_on_db().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, done) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    for tool in [
        json!({ "name": "web.read", "kind": "webhook", "url": app, "outside": true }),
        json!({ "name": "posts.publish", "kind": "webhook", "url": app, "needs_approval": true }),
    ] {
        let added = http()
            .post(format!("{addr}/v1/tools"))
            .bearer_auth(&key)
            .json(&tool)
            .send()
            .await
            .unwrap();
        assert_eq!(added.status(), StatusCode::CREATED);
    }
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(
            &json!({ "instructions": "Publish posts.", "profile_id": profile, "model": "qwen2.5:7b",
                        "daily_budget_usd": 5.0, "tools": ["web.read", "posts.publish"] }),
        )
        .send()
        .await
        .unwrap();
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let rosa = person_with_passkey(&addr, &key, "Rosa", &mut device).await;

    let run = ask_run(&addr, &key, &agent, "hang around").await;
    let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
    let session = started["session_id"].as_str().unwrap();
    let service = fake.manifest(session)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let call = |name: &'static str, text: &'static str| {
        mcp(
            url,
            token,
            session,
            "tools/call",
            json!({ "name": name, "arguments": { "text": text } }),
        )
    };

    // The agent reads something from outside, then proposes a post: the
    // post waits, and is marked as following an outside read.
    call("web.read", "the news").await;
    let (_, proposed) = call("posts.publish", "Launch day").await;
    let waiting = &proposed["result"]["structuredContent"];
    assert_eq!(waiting["status"], "pending", "{proposed}");
    let proposal = waiting["approval_id"].as_str().unwrap().to_string();
    assert_eq!(done.load(Ordering::Relaxed), 1, "only the read was done");
    let listed: Value = http()
        .get(format!("{addr}/v1/approvals?status=pending"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["approvals"][0]["id"], proposal.as_str());
    assert_eq!(listed["approvals"][0]["untrusted"], true);
    assert_eq!(listed["approvals"][0]["arguments"]["text"], "Launch day");

    // A key alone cannot decide: it must name a person, and finishing takes
    // their passkey's assertion for this very decision.
    let unnamed = http()
        .post(format!("{addr}/v1/approvals/{proposal}/decide/start"))
        .bearer_auth(&key)
        .json(&json!({ "decision": "approve" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unnamed.status(), StatusCode::BAD_REQUEST);
    let approve = passkey_decision(&addr, &key, &proposal, &rosa, "approve", &mut device).await;
    let mut switched = approve.clone();
    switched["decision"] = json!("decline");
    let refused = http()
        .post(format!("{addr}/v1/approvals/{proposal}/decide/finish"))
        .bearer_auth(&key)
        .json(&switched)
        .send()
        .await
        .unwrap();
    assert_eq!(
        refused.status(),
        StatusCode::BAD_REQUEST,
        "signed to approve, not decline"
    );
    let refused = http()
        .post(format!("{addr}/v1/approvals/{proposal}/decide/finish"))
        .bearer_auth(&key)
        .json(&approve)
        .send()
        .await
        .unwrap();
    assert_eq!(
        refused.status(),
        StatusCode::BAD_REQUEST,
        "a ceremony is used once"
    );
    assert_eq!(done.load(Ordering::Relaxed), 1);

    let approve = passkey_decision(&addr, &key, &proposal, &rosa, "approve", &mut device).await;
    let decided = http()
        .post(format!("{addr}/v1/approvals/{proposal}/decide/finish"))
        .bearer_auth(&key)
        .json(&approve)
        .send()
        .await
        .unwrap();
    assert_eq!(decided.status(), StatusCode::OK);
    let decided: Value = decided.json().await.unwrap();
    assert_eq!(decided["status"], "approved", "{decided}");
    assert_eq!(
        decided["decided_by"],
        json!({ "kind": "person", "id": rosa })
    );
    assert_eq!(decided["result"]["draft"], "Draft: Launch day");
    assert!(decided["done_at"].is_string());
    assert_eq!(done.load(Ordering::Relaxed), 2, "done once, on approval");

    // Rosa's grade may decide drafts only, so not the next post.
    let grade: Value = http()
        .post(format!("{addr}/v1/grades"))
        .bearer_auth(&key)
        .json(&json!({ "slug": "editor", "name": "Editor", "level": 1, "may_decide": ["posts.draft"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let member = http()
        .post(format!("{addr}/v1/members"))
        .bearer_auth(&key)
        .json(&json!({ "kind": "person", "person_id": rosa, "grade_id": grade["id"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(member.status(), StatusCode::CREATED);
    let (_, again) = call("posts.publish", "Day two").await;
    let second = again["result"]["structuredContent"]["approval_id"]
        .as_str()
        .unwrap()
        .to_string();
    let forbidden = http()
        .post(format!("{addr}/v1/approvals/{second}/decide/start"))
        .bearer_auth(&key)
        .json(&json!({ "person_id": rosa, "decision": "approve" }))
        .send()
        .await
        .unwrap();
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);
    let why: Value = forbidden.json().await.unwrap();
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("Rosa's grade, Editor, may not decide posts.publish"),
        "{why}"
    );

    // Left waiting past its time, it expires.
    connect(&db)
        .await
        .execute(
            "UPDATE agent_runtime.proposals SET expires_at = now() - interval '1 minute' WHERE id::text = $1",
            &[&second],
        )
        .await
        .unwrap();
    let mut expired = Value::Null;
    for _ in 0..250 {
        expired = http()
            .get(format!("{addr}/v1/approvals/{second}"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if expired["status"] == "expired" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(expired["status"], "expired");

    let events: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let seen: Vec<(String, String)> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["action"].as_str().unwrap().to_string(),
                e["actor"]["kind"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    for (action, by) in [
        ("approval.made", "agent"),
        ("approval.approved", "person"),
        ("approval.done", "system"),
        ("approval.expired", "system"),
    ] {
        assert!(
            seen.contains(&(action.to_string(), by.to_string())),
            "{action} by {by}: {seen:?}"
        );
    }
}

/// Has the passkey on `device` answer a ceremony started at `start` with
/// `body`, sent with `token`: the finishing request's body, with `extra`
/// added.
async fn passkey_answer(
    addr: &str,
    token: &str,
    start: &str,
    body: Value,
    device: &mut webauthn_authenticator_rs::WebauthnAuthenticator<
        webauthn_authenticator_rs::softpasskey::SoftPasskey,
    >,
) -> Value {
    let started = http()
        .post(format!("{addr}{start}"))
        .bearer_auth(token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(started.status(), StatusCode::OK, "{start}");
    let started: Value = started.json().await.unwrap();
    let options = serde_json::from_value(started["options"].clone()).unwrap();
    let assertion = device
        .do_authentication(url::Url::parse(ORIGIN).unwrap(), options)
        .unwrap();
    let mut answer = body;
    answer["ceremony"] = started["ceremony"].clone();
    answer["credential"] = serde_json::to_value(assertion).unwrap();
    answer.as_object_mut().unwrap().remove("person_id");
    answer
}

/// RFC 0011's exit: a tool lowered to `session` by its person's passkey
/// has its next proposal approved by that person's device session and
/// done; a `passkey` tool's proposal is refused at `decide`; the key is
/// refused lowering a tool, and its catalog update leaves a lowered tool
/// lowered; a confirm ceremony answers the words it signed and is in the
/// chain.
#[tokio::test]
async fn a_tool_decided_with_a_session_is_approved_from_a_device() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;

    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, done) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    let publish =
        json!({ "name": "posts.publish", "kind": "webhook", "url": app, "needs_approval": true });
    let added: Value = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(&key)
        .json(&publish)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        added["decide_with"], "passkey",
        "a tool starts with a passkey"
    );
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(
            &json!({ "instructions": "Publish posts.", "profile_id": profile, "model": "qwen2.5:7b",
                        "daily_budget_usd": 5.0, "tools": ["posts.publish"] }),
        )
        .send()
        .await
        .unwrap();
    let mut passkey = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let ada = person_with_passkey(&addr, &key, "Ada", &mut passkey).await;
    let session = sign_in(&addr, &ada, &mut passkey).await;
    let issued: Value = http()
        .post(format!("{addr}/v1/sessions"))
        .bearer_auth(&session)
        .json(&json!({ "name": "Menu bar app" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let device = issued["token"].as_str().unwrap().to_string();

    let run = ask_run(&addr, &key, &agent, "hang around").await;
    let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
    let aw_session = started["session_id"].as_str().unwrap().to_string();
    let service = fake.manifest(&aw_session)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    let propose = |text: &'static str| {
        let (url, token, aw_session) = (url.clone(), token.clone(), aw_session.clone());
        async move {
            let (_, proposed) = mcp(
                &url,
                &token,
                &aw_session,
                "tools/call",
                json!({ "name": "posts.publish", "arguments": { "text": text } }),
            )
            .await;
            proposed["result"]["structuredContent"]["approval_id"]
                .as_str()
                .unwrap()
                .to_string()
        }
    };
    let post = |path: String, token: String, body: Value| {
        let request = http()
            .post(format!("{addr}{path}"))
            .bearer_auth(token)
            .json(&body)
            .send();
        async move { request.await.unwrap() }
    };

    // While the tool decides with a passkey, a session cannot decide.
    let first = propose("Launch day").await;
    let refused = post(
        format!("/v1/approvals/{first}/decide"),
        device.clone(),
        json!({ "decision": "approve" }),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let why: Value = refused.json().await.unwrap();
    assert_eq!(why["error"]["code"], "passkey", "{why}");

    // Neither the key nor a device may lower it.
    let lower = json!({ "decide_with": "session" });
    let by_key = http()
        .put(format!("{addr}/v1/tools/posts.publish/decide-with"))
        .bearer_auth(&key)
        .json(&lower)
        .send()
        .await
        .unwrap();
    assert_eq!(by_key.status(), StatusCode::FORBIDDEN);
    for token in [&key, &device] {
        let r = post(
            "/v1/tools/posts.publish/decide-with/start".into(),
            token.to_string(),
            lower.clone(),
        )
        .await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN);
    }

    // The person's passkey lowers it, signing that value alone.
    let answer = passkey_answer(
        &addr,
        &session,
        "/v1/tools/posts.publish/decide-with/start",
        lower.clone(),
        &mut passkey,
    )
    .await;
    let mut switched = answer.clone();
    switched["decide_with"] = json!("passkey");
    let r = post(
        "/v1/tools/posts.publish/decide-with/finish".into(),
        session.clone(),
        switched,
    )
    .await;
    assert_eq!(r.status(), StatusCode::BAD_REQUEST, "signed for session");
    let answer = passkey_answer(
        &addr,
        &session,
        "/v1/tools/posts.publish/decide-with/start",
        lower.clone(),
        &mut passkey,
    )
    .await;
    let lowered = post(
        "/v1/tools/posts.publish/decide-with/finish".into(),
        session.clone(),
        answer,
    )
    .await;
    assert_eq!(lowered.status(), StatusCode::OK);
    assert_eq!(
        lowered.json::<Value>().await.unwrap()["decide_with"],
        "session"
    );

    // The application puts its catalog on the server again: still lowered.
    let replaced: Value = http()
        .put(format!("{addr}/v1/tools/posts.publish"))
        .bearer_auth(&key)
        .json(&publish)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(replaced["decide_with"], "session", "{replaced}");

    // The key still cannot decide; the device can, and the post is done.
    let r = post(
        format!("/v1/approvals/{first}/decide"),
        key.clone(),
        json!({ "decision": "approve" }),
    )
    .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
    let decided = post(
        format!("/v1/approvals/{first}/decide"),
        device.clone(),
        json!({ "decision": "approve" }),
    )
    .await;
    assert_eq!(decided.status(), StatusCode::OK);
    let decided: Value = decided.json().await.unwrap();
    assert_eq!(decided["status"], "approved", "{decided}");
    assert_eq!(
        decided["decided_by"],
        json!({ "kind": "person", "id": ada })
    );
    assert_eq!(decided["result"]["draft"], "Draft: Launch day");
    assert_eq!(done.load(Ordering::Relaxed), 1);

    // Raised again by the key, it needs the passkey once more.
    let raised: Value = http()
        .put(format!("{addr}/v1/tools/posts.publish/decide-with"))
        .bearer_auth(&key)
        .json(&json!({ "decide_with": "passkey" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(raised["decide_with"], "passkey");
    let second = propose("Day two").await;
    let r = post(
        format!("/v1/approvals/{second}/decide"),
        session.clone(),
        json!({ "decision": "decline" }),
    )
    .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);

    // The confirm ceremony signs the application's own words, and only
    // those.
    let what = "Hire Rosa as a writer";
    let r = post(
        "/v1/confirm/start".into(),
        key.clone(),
        json!({ "person_id": ada, "what": "x".repeat(201) }),
    )
    .await;
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let answer = passkey_answer(
        &addr,
        &key,
        "/v1/confirm/start",
        json!({ "person_id": ada, "what": what }),
        &mut passkey,
    )
    .await;
    let mut other = answer.clone();
    other["what"] = json!("Hire Rosa as a lead");
    let r = post("/v1/confirm/finish".into(), key.clone(), other).await;
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let answer = passkey_answer(
        &addr,
        &key,
        "/v1/confirm/start",
        json!({ "person_id": ada, "what": what }),
        &mut passkey,
    )
    .await;
    let confirmed = post("/v1/confirm/finish".into(), key.clone(), answer).await;
    assert_eq!(confirmed.status(), StatusCode::OK);
    let confirmed: Value = confirmed.json().await.unwrap();
    assert_eq!(
        (&confirmed["person_id"], &confirmed["what"]),
        (&json!(ada), &json!(what))
    );

    let audit: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let events = audit["events"].as_array().unwrap();
    let find = |action: &str| -> Vec<Value> {
        events
            .iter()
            .filter(|e| e["action"] == action)
            .map(data_of)
            .collect()
    };
    assert_eq!(find("approval.approved")[0]["with"], "device");
    let set = find("tool.decide_with_set");
    assert!(
        set.contains(&json!({ "tool": "posts.publish", "from": "passkey", "to": "session" })),
        "{set:?}"
    );
    assert!(
        set.contains(&json!({ "tool": "posts.publish", "from": "session", "to": "passkey" })),
        "{set:?}"
    );
    assert_eq!(find("person.confirmed"), vec![json!({ "what": what })]);
}

/// Brave Search as the broker reaches it: one result for a search sent
/// with the right key, 401 otherwise. Answers its address and how many
/// searches it answered.
async fn fake_brave() -> (String, Arc<AtomicU64>) {
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    let searched = Arc::new(AtomicU64::new(0));
    let counted = searched.clone();
    let app = axum::Router::new().route(
        "/search",
        axum::routing::get(move |headers: HeaderMap| {
            let counted = counted.clone();
            async move {
                let key = headers
                    .get("X-Subscription-Token")
                    .and_then(|v| v.to_str().ok());
                if key != Some(BRAVE_KEY) {
                    return axum::http::StatusCode::UNAUTHORIZED.into_response();
                }
                counted.fetch_add(1, Ordering::Relaxed);
                axum::Json(json!({ "web": { "results": [{
                    "url": "https://example.com/rust", "title": "<strong>Rust</strong> news",
                    "description": "What changed.", "age": "2 days ago",
                }] } }))
                .into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}/search", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, searched)
}

const BRAVE_KEY: &str = "brv-test-key-1";

/// Anthropic's Messages API as the broker reaches it for a search: the
/// relay turn's web search result for a request sent with the right key,
/// 401 otherwise. Answers its address and how many searches it answered.
async fn fake_anthropic() -> (String, Arc<AtomicU64>) {
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    let searched = Arc::new(AtomicU64::new(0));
    let counted = searched.clone();
    let app = axum::Router::new().route(
        "/v1/messages",
        axum::routing::post(move |headers: HeaderMap, axum::Json(body): axum::Json<Value>| {
            let counted = counted.clone();
            async move {
                if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some(ANTHROPIC_KEY) {
                    return axum::http::StatusCode::UNAUTHORIZED.into_response();
                }
                assert_eq!(body["model"], runtime::web::ANTHROPIC_MODEL);
                counted.fetch_add(1, Ordering::Relaxed);
                axum::Json(json!({ "content": [
                    { "type": "server_tool_use", "input": { "query": body["messages"][0]["content"] } },
                    { "type": "web_search_tool_result", "content": [
                        { "type": "web_search_result", "url": "https://example.org/anthropic",
                          "title": "Found by Anthropic", "page_age": "1 day ago" },
                    ]},
                    { "type": "text", "text": "done" },
                ]}))
                .into_response()
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}/v1/messages", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, searched)
}

const ANTHROPIC_KEY: &str = "ant-test-key-1";

/// The web connector searches with the model provider's own search before
/// Brave's, unless its setting `engine` names one; a named engine without
/// its key says so.
#[tokio::test]
async fn web_search_follows_the_engine_setting() {
    let (brave, brave_searched) = fake_brave().await;
    let (anthropic, anthropic_searched) = fake_anthropic().await;
    let s = start_with_search(&brave, "http://127.0.0.1:9/", &anthropic).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let (caller, _) = key_with(addr, key, "desk", &["connectors:call"]).await;
    let allowed = http()
        .put(format!("{addr}/v1/connections/web/application-actions"))
        .bearer_auth(&session)
        .json(&json!({ "actions": ["web.search"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), StatusCode::OK);
    for (secret, value) in [
        ("anthropic_api_key", ANTHROPIC_KEY),
        ("brave_search_api_key", BRAVE_KEY),
    ] {
        let put = http()
            .put(format!("{addr}/v1/connectors/web/secrets/{secret}"))
            .bearer_auth(&session)
            .json(&json!({ "value": value }))
            .send()
            .await
            .unwrap();
        assert_eq!(put.status(), StatusCode::NO_CONTENT, "{secret}");
    }
    let search = || async {
        let r = http()
            .post(format!("{addr}/v1/connections/web/calls"))
            .bearer_auth(&caller)
            .json(&json!({ "action": "web.search", "input": { "query": "rust" } }))
            .send()
            .await
            .unwrap();
        (r.status(), r.json::<Value>().await.unwrap())
    };
    let engine = |name: &str| {
        let r = http()
            .put(format!("{addr}/v1/connectors/web/settings"))
            .bearer_auth(&session)
            .json(&json!({ "engine": name }));
        async move { r.send().await.unwrap().status() }
    };

    // Automatic: the model provider's search, though Brave's key is set.
    let (status, found) = search().await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert!(found.to_string().contains("Found by Anthropic"), "{found}");
    assert_eq!(
        (
            anthropic_searched.load(Ordering::Relaxed),
            brave_searched.load(Ordering::Relaxed)
        ),
        (1, 0)
    );

    // Named: Brave.
    assert_eq!(engine("brave").await, StatusCode::OK);
    let (status, found) = search().await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(brave_searched.load(Ordering::Relaxed), 1);

    // Named, without its key: it says which.
    assert_eq!(engine("deepseek").await, StatusCode::OK);
    let (status, why) = search().await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("set to search with deepseek, and its key is not set"),
        "{why}"
    );
}

/// A person signed in with a new passkey: their session.
async fn signed_in_person(addr: &str, key: &str, name: &str) -> String {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let person = person_with_passkey(addr, key, name, &mut device).await;
    sign_in(addr, &person, &mut device).await
}

/// Signs `person` in with the passkey on `device`: their passkey session.
async fn sign_in(
    addr: &str,
    person: &str,
    device: &mut webauthn_authenticator_rs::WebauthnAuthenticator<
        webauthn_authenticator_rs::softpasskey::SoftPasskey,
    >,
) -> String {
    let started: Value = http()
        .post(format!("{addr}/v1/passkeys/sign-in/start"))
        .json(&json!({ "person_id": person }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let options = serde_json::from_value(started["options"].clone()).unwrap();
    let assertion = device
        .do_authentication(url::Url::parse(ORIGIN).unwrap(), options)
        .unwrap();
    let signed_in: Value = http()
        .post(format!("{addr}/v1/passkeys/sign-in/finish"))
        .json(&json!({ "ceremony": started["ceremony"], "credential": assertion }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    signed_in["session"].as_str().unwrap().to_string()
}

/// Step 4's last exit (RFC 0002): an agent calls web.search through the
/// gateway; the broker answers with the key read from its store, which the
/// server never reads; a person's session puts the key and an API key
/// cannot; a run's grants are revoked when it ends.
#[tokio::test]
async fn an_agent_searches_the_web_through_the_broker() {
    let (brave, searched) = fake_brave().await;
    let fake = common::Fake::start().await;
    let s = start_with_broker(&brave).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let secret_url = format!("{addr}/v1/connectors/web/secrets/brave_search_api_key");

    // The connector, with its key not set yet.
    let listed: Value = http()
        .get(format!("{addr}/v1/connectors"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["store"]["status"], "ok", "{listed}");
    let web = &listed["connectors"][0];
    assert_eq!(web["name"], "web");
    assert_eq!(web["actions"][0]["name"], "web.search");
    assert_eq!(
        web["secrets"],
        json!([
            { "name": "deepseek_api_key", "set": false },
            { "name": "anthropic_api_key", "set": false },
            { "name": "brave_search_api_key", "set": false },
        ])
    );

    // An API key may not give the project a key; a person may.
    let refused = http()
        .put(&secret_url)
        .bearer_auth(key)
        .json(&json!({ "value": BRAVE_KEY }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert!(!s.secrets.exists(), "nothing reached the store");
    let session = signed_in_person(addr, key, "Rosa").await;
    let put = http()
        .put(&secret_url)
        .bearer_auth(&session)
        .json(&json!({ "value": BRAVE_KEY }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::NO_CONTENT);
    let project: Value = http()
        .get(format!("{addr}/v1/project"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let project_id = project["id"].as_str().unwrap();
    let stored = std::fs::read_to_string(&s.secrets).unwrap();
    assert_eq!(
        stored,
        format!("{project_id}-web-brave_search_api_key = {BRAVE_KEY}\n"),
        "kept under the project's own name"
    );
    let checked: Value = http()
        .post(format!("{secret_url}/check"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(checked["ok"], true, "{checked}");

    // The catalog takes the action from its manifest; a name that is not
    // an action is refused.
    let unknown = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .json(&json!({ "name": "web.find", "kind": "connector" }))
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), StatusCode::BAD_REQUEST);
    let added: Value = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .json(&json!({ "name": "web.search", "kind": "connector", "outside": false }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(added["outside"], true, "the manifest says what it is");
    assert_eq!(added["input_schema"]["required"], json!(["query"]));
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(key)
        .json(
            &json!({ "instructions": "Find news.", "profile_id": profile, "model": "qwen2.5:7b",
                        "daily_budget_usd": 5.0, "tools": ["web.search"] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);

    let run = ask_run(addr, key, &agent, "hang around").await;
    let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session_id);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let (_, listed) = mcp(url, token, session_id, "tools/list", json!({})).await;
    assert_eq!(listed["result"]["tools"][0]["name"], "web.search");

    let (_, found) = mcp(
        url,
        token,
        session_id,
        "tools/call",
        json!({ "name": "web.search", "arguments": { "query": "rust", "count": 3 } }),
    )
    .await;
    assert_eq!(
        found["result"]["structuredContent"]["results"][0],
        json!({ "url": "https://example.com/rust", "title": "Rust news",
                "description": "What changed.", "age": "2 days ago" }),
        "{found}"
    );
    assert_eq!(
        searched.load(Ordering::Relaxed),
        2,
        "the check, then the search"
    );
    let (_, bad) = mcp(
        url,
        token,
        session_id,
        "tools/call",
        json!({ "name": "web.search", "arguments": { "query": "rust", "count": 50 } }),
    )
    .await;
    assert_eq!(bad["result"]["isError"], true, "{bad}");

    // The use is in the audit chain, by the broker; the key is nowhere.
    let audit = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!audit.contains(BRAVE_KEY), "no key in the audit chain");
    let audit: Value = serde_json::from_str(&audit).unwrap();
    let actions: Vec<(&str, &str)> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["action"].as_str().unwrap(),
                e["actor"]["id"].as_str().unwrap_or(""),
            )
        })
        .collect();
    assert!(
        actions.contains(&("secret.used", "fella-broker")),
        "{actions:?}"
    );
    assert!(actions.iter().any(|(a, _)| *a == "secret.set"));
    assert!(actions.iter().any(|(a, _)| *a == "secret.checked"));

    // Stopped, the run's grant is revoked, and the broker refuses it.
    let stopped = http()
        .post(format!("{addr}/v1/runs/{run}/stop"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap();
    assert_eq!(stopped.status(), StatusCode::OK);
    let db = connect(&s.url).await;
    let mut revoked = false;
    for _ in 0..250 {
        let row = db
            .query_one(
                "SELECT count(*) FILTER (WHERE revoked_at IS NULL), count(*) FROM agent_coffer.grants
                 WHERE holder = $1",
                &[&format!("run:{run}")],
            )
            .await
            .unwrap();
        let (live, all): (i64, i64) = (row.get(0), row.get(1));
        assert_eq!(
            all, 3,
            "a grant for each key the connector takes, DeepSeek's, Anthropic's and Brave's"
        );
        if live == 0 {
            revoked = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert!(revoked, "the ended run's grant was revoked");
    let broker = runtime::broker::Client::new(&s.socket).unwrap();
    let after = broker
        .perform(&runtime::broker::Perform {
            project_id: project_id.to_string(),
            holder: format!("run:{run}"),
            tool: "web.search".into(),
            arguments: json!({ "query": "rust" }),
            settings: Default::default(),
        })
        .await
        .unwrap_err();
    assert!(after.contains("no live grant"), "{after}");
    assert_eq!(
        searched.load(Ordering::Relaxed),
        2,
        "nothing searched after"
    );

    // Removed by a person, never by a key.
    let refused = http()
        .delete(&secret_url)
        .bearer_auth(key)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let removed = http()
        .delete(&secret_url)
        .bearer_auth(&session)
        .send()
        .await
        .unwrap();
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    assert_eq!(std::fs::read_to_string(&s.secrets).unwrap(), "");
}

/// Item 1 on the way to an application with departments: a member is
/// paused, resumed and retired; runs carry labels; and budgets on a label,
/// a group and the project hold runs and cap what each may spend.
#[tokio::test]
async fn agents_are_paused_retired_and_held_by_budgets() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let send = |method: reqwest::Method, path: &str, body: Option<Value>| {
        let req = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(&key);
        match body {
            Some(b) => req.json(&b),
            None => req,
        }
        .send()
    };
    let ask = |task: &str, labels: Value| {
        let body = json!({ "agent_id": agent, "task": task, "labels": labels });
        let r = send(reqwest::Method::POST, "/v1/runs", Some(body));
        async move { r.await.unwrap().json::<Value>().await.unwrap() }
    };
    let ended = |id: Value| {
        let id = id.as_str().unwrap().to_string();
        let (addr, key) = (addr.clone(), key.clone());
        async move { wait_run(&addr, &key, &id, |r| r["status"] == "ended").await }
    };
    let status = |s: &str| {
        let r = send(
            reqwest::Method::PUT,
            &format!("/v1/members/{agent}/status"),
            Some(json!({ "status": s, "reason": "testing" })),
        );
        async move { r.await.unwrap() }
    };

    // Paused: held, with a sentence; resumed: it runs.
    assert_eq!(
        status("paused").await.json::<Value>().await.unwrap()["status"],
        "paused"
    );
    let held = ask("Draft a post.", json!([])).await;
    assert_eq!(held["outcome"], "blocked");
    assert_eq!(
        held["reason"],
        "Ben is paused: it starts no run until it is resumed"
    );
    status("active").await;
    let run = ended(ask("Draft a post.", json!([])).await["id"].clone()).await;
    assert_eq!(run["outcome"], "done");

    // A label's budget caps the runs that carry it, and then holds them.
    let bad = send(
        reqwest::Method::POST,
        "/v1/runs",
        Some(json!({ "agent_id": agent, "task": "x", "labels": ["Story 1"] })),
    )
    .await
    .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let set = send(
        reqwest::Method::PUT,
        "/v1/budgets",
        Some(
            json!({ "scope": "label", "scope_id": "story:1", "period": "month", "limit_usd": 0.5 }),
        ),
    )
    .await
    .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let first = ask("spend everything", json!(["story:1", "origin:story"])).await;
    assert_eq!(first["budget_usd"], 0.5, "what the label has left");
    let first = ended(first["id"].clone()).await;
    assert_eq!(
        (first["outcome"].as_str(), first["cost_usd"].as_f64()),
        (Some("budget_exceeded"), Some(0.5))
    );
    assert_eq!(first["labels"], json!(["story:1", "origin:story"]));
    let held = ask("Draft a post.", json!(["story:1"])).await;
    assert_eq!(
        held["reason"],
        "the label story:1 has spent its $0.5 for this month"
    );
    let other = ended(ask("Draft a post.", json!(["story:2"])).await["id"].clone()).await;
    assert_eq!(other["outcome"], "done", "another label is not held");
    let by_label: Value = send(reqwest::Method::GET, "/v1/runs?label=story:1", None)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        by_label["runs"].as_array().unwrap().len(),
        2,
        "the capped run and the held one"
    );

    // A group's budget counts its members' spend: $1.00 so far today.
    let members: Value = send(reqwest::Method::GET, "/v1/members", None)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let group = members["members"][0]["group_id"]
        .as_str()
        .unwrap()
        .to_string();
    let budget: Value = send(
        reqwest::Method::PUT,
        "/v1/budgets",
        Some(json!({ "scope": "group", "scope_id": group, "period": "day", "limit_usd": 1.0 })),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(budget["spent_usd"], 1.0);
    let held = ask("Draft a post.", json!([])).await;
    assert_eq!(held["reason"], "Social has spent its $1 for this day");
    let removed = send(
        reqwest::Method::DELETE,
        &format!("/v1/budgets/{}", budget["id"].as_str().unwrap()),
        None,
    )
    .await
    .unwrap();
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let listed: Value = send(reqwest::Method::GET, "/v1/budgets", None)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        listed["budgets"].as_array().unwrap().len(),
        1,
        "the label's is left"
    );

    // Retired: it no longer leads its group, and its run stops.
    let led = send(
        reqwest::Method::PUT,
        &format!("/v1/groups/{group}"),
        Some(json!({ "name": "Social", "lead_id": agent })),
    )
    .await
    .unwrap();
    assert_eq!(led.status(), StatusCode::OK);
    let going = ask("hang around", json!([])).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    wait_run(&addr, &key, &going, |r| r["session_id"].is_string()).await;
    let retired: Value = status("retired").await.json().await.unwrap();
    assert_eq!(retired["status"], "retired");
    let stopped = wait_run(&addr, &key, &going, |r| r["status"] == "ended").await;
    assert_eq!(
        (stopped["outcome"].as_str(), stopped["reason"].as_str()),
        (Some("cancelled"), Some("Ben was retired"))
    );
    let groups: Value = send(reqwest::Method::GET, "/v1/groups", None)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(groups["groups"][0]["lead_id"].is_null(), "{groups}");
    assert_eq!(status("paused").await.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        ask("Draft a post.", json!([])).await["reason"],
        "Ben is retired"
    );

    // Reinstated (RFC 0049): active again and runs, but leads no group
    // until given one.
    let back: Value = status("active").await.json().await.unwrap();
    assert_eq!(back["status"], "active");
    let again = ask("Draft a post.", json!([])).await;
    assert_ne!(again["status"], "ended", "{again}");
    let groups: Value = send(reqwest::Method::GET, "/v1/groups", None)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(groups["groups"][0]["lead_id"].is_null(), "{groups}");

    let audit: Value = send(reqwest::Method::GET, "/v1/audit?limit=200", None)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let actions: Vec<&str> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    for a in [
        "member.paused",
        "member.resumed",
        "member.retired",
        "member.reinstated",
        "budget.set",
        "budget.removed",
    ] {
        assert!(actions.contains(&a), "{a} in {actions:?}");
    }
}

/// RFC 0004's delivery to people: a notice written in a transaction reaches
/// its person's feed, waited for; only that person reads it or marks it
/// seen, and never with an API key.
#[tokio::test]
async fn a_person_reads_their_notices_on_their_feed() {
    let s = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let rosa = signed_in_person(addr, key, "Rosa").await;
    let ben = signed_in_person(addr, &rosa, "Ben").await;
    let feed = |session: &str, query: &str| {
        let r = http()
            .get(format!("{addr}/v1/notifications/feed{query}"))
            .bearer_auth(session)
            .send();
        async move { r.await.unwrap() }
    };
    assert_eq!(feed(key, "").await.status(), StatusCode::FORBIDDEN);
    let start: Value = feed(&rosa, "").await.json().await.unwrap();
    let cursor = start["cursor"].as_i64().unwrap();

    // Told in a transaction, as an escalation will be.
    let people: Value = http()
        .get(format!("{addr}/v1/people"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rosa_id = people["people"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "Rosa")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let pool = pool(&s.url).unwrap();
    let mut conn = pool.get().await.unwrap();
    let tx = conn.transaction().await.unwrap();
    let notice = agent_herald::Notice::new(
        "escalation.raised",
        agent_herald::Severity::Urgent,
        "Ada's runs keep failing",
    )
    .body("Her last two runs ended in error.")
    .key("test-notice-1");
    runtime::notices::tell(&*tx, &[rosa_id], &notice)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    let got: Value = feed(&rosa, &format!("?after={cursor}&wait=10"))
        .await
        .json()
        .await
        .unwrap();
    let message = &got["messages"][0];
    assert_eq!(
        (message["title"].as_str(), message["severity"].as_str()),
        (Some("Ada's runs keep failing"), Some("urgent")),
        "{got}"
    );
    let notice_id = message["notifications"][0].as_i64().unwrap();
    let theirs: Value = feed(&ben, &format!("?after={cursor}"))
        .await
        .json()
        .await
        .unwrap();
    assert!(
        theirs["messages"].as_array().unwrap().is_empty(),
        "only Rosa's"
    );

    let seen = |session: &str| {
        let r = http()
            .post(format!("{addr}/v1/notifications/{notice_id}/seen"))
            .bearer_auth(session)
            .send();
        async move { r.await.unwrap() }
    };
    assert_eq!(
        seen(&ben).await.status(),
        StatusCode::NOT_FOUND,
        "not Ben's"
    );
    let marked: Value = seen(&rosa).await.json().await.unwrap();
    assert_eq!(marked["was_new"], true);
    let again: Value = seen(&rosa).await.json().await.unwrap();
    assert_eq!(again["was_new"], false);
}

/// RFC 0007: an application tells its people of its own things, clears them
/// by key, and each person lists their notices, sets when they are told,
/// and marks one seen, which clears its key and ends an escalation.
#[tokio::test]
async fn an_application_tells_its_people() {
    let s = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let rosa = signed_in_person(addr, key, "Rosa").await;
    let ben = signed_in_person(addr, &rosa, "Ben").await;
    let call = |method: reqwest::Method, path: &str, who: &str, body: Option<Value>| {
        let mut req = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(who);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req.send();
        async move {
            let resp = r.await.unwrap();
            let status = resp.status();
            (status, resp.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let people = call(reqwest::Method::GET, "/v1/people", key, None).await.1;
    let id_of = |name: &str| {
        people["people"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == name)
            .unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let ben_id = id_of("Ben");
    let send = |body: Value| call(reqwest::Method::POST, "/v1/notifications", key, Some(body));

    // To everyone, then to one.
    let (status, all) = send(json!({
        "kind": "budget.near", "severity": "action", "title": "90% of the month", "body": "Runs stop at the cap.",
        "link": "/budget", "key": "budget:oct",
    }))
    .await;
    assert_eq!(status, StatusCode::CREATED, "{all}");
    assert_eq!(all["notifications"].as_array().unwrap().len(), 2);
    let (status, one) = send(json!({
        "kind": "backup.failed", "severity": "urgent", "title": "The backup failed", "people": [ben_id],
    }))
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(one["notifications"].as_array().unwrap().len(), 1);

    // Refused: a stranger, no one, the server's kinds, a bad kind or severity.
    for body in [
        json!({ "kind": "x.y", "severity": "info", "title": "t", "people": ["0196f6a2-0000-7000-8000-000000000001"] }),
        json!({ "kind": "x.y", "severity": "info", "title": "t", "people": [] }),
        json!({ "kind": "escalation.raised", "severity": "info", "title": "t" }),
        json!({ "kind": "Bad Kind", "severity": "info", "title": "t" }),
        json!({ "kind": "x.y", "severity": "loud", "title": "t" }),
        json!({ "kind": "x.y", "severity": "info", "title": " " }),
    ] {
        let (status, answer) = send(body.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body}: {answer}");
        assert_eq!(answer["error"]["code"], "invalid");
    }

    // A key without the scope is refused.
    let (_, made) = call(
        reqwest::Method::POST,
        "/v1/keys",
        key,
        Some(json!({ "name": "reader", "scopes": ["audit:read"] })),
    )
    .await;
    let reader = made["secret"].as_str().unwrap().to_string();
    let body = json!({ "kind": "x.y", "severity": "info", "title": "t" });
    assert_eq!(
        call(
            reqwest::Method::POST,
            "/v1/notifications",
            &reader,
            Some(body)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            reqwest::Method::POST,
            "/v1/notifications/acknowledge",
            &reader,
            Some(json!({ "key": "budget:oct" }))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    // Lists are a person's own; an API key has none.
    assert_eq!(
        call(reqwest::Method::GET, "/v1/notifications", key, None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (_, rosas) = call(reqwest::Method::GET, "/v1/notifications", &rosa, None).await;
    assert_eq!(
        rosas["notifications"].as_array().unwrap().len(),
        1,
        "{rosas}"
    );
    assert_eq!(
        (rosas["unacknowledged"].as_i64(), rosas["urgent"].as_i64()),
        (Some(1), Some(0))
    );
    let first = &rosas["notifications"][0];
    assert_eq!(
        (
            first["title"].as_str(),
            first["severity"].as_str(),
            first["link"].as_str()
        ),
        (Some("90% of the month"), Some("action"), Some("/budget"))
    );
    assert!(first["acknowledged_at"].is_null());
    let (_, bens) = call(
        reqwest::Method::GET,
        "/v1/notifications?limit=1",
        &ben,
        None,
    )
    .await;
    assert_eq!(bens["notifications"].as_array().unwrap().len(), 1);
    assert_eq!(
        bens["notifications"][0]["kind"], "backup.failed",
        "newest first"
    );
    assert_eq!(
        (bens["unacknowledged"].as_i64(), bens["urgent"].as_i64()),
        (Some(2), Some(1))
    );
    let before = bens["notifications"][0]["id"].as_i64().unwrap();
    let (_, older) = call(
        reqwest::Method::GET,
        &format!("/v1/notifications?before={before}"),
        &ben,
        None,
    )
    .await;
    assert_eq!(older["notifications"][0]["kind"], "budget.near");

    // Acknowledging the key clears it for everyone, and only it.
    let (status, acked) = call(
        reqwest::Method::POST,
        "/v1/notifications/acknowledge",
        key,
        Some(json!({ "key": "budget:oct" })),
    )
    .await;
    assert_eq!(
        (status, acked["acknowledged"].as_i64()),
        (StatusCode::OK, Some(2))
    );
    let (_, rosas) = call(reqwest::Method::GET, "/v1/notifications", &rosa, None).await;
    assert_eq!(rosas["unacknowledged"], 0);
    assert!(rosas["notifications"][0]["acknowledged_at"].is_string());
    let (_, bens) = call(reqwest::Method::GET, "/v1/notifications", &ben, None).await;
    assert_eq!(
        (bens["unacknowledged"].as_i64(), bens["urgent"].as_i64()),
        (Some(1), Some(1))
    );

    // Settings: a default, a round trip, and refusals.
    let (_, def) = call(
        reqwest::Method::GET,
        "/v1/notifications/settings",
        &rosa,
        None,
    )
    .await;
    assert_eq!(
        def,
        json!({ "time_zone": "UTC", "quiet_from": null, "quiet_to": null, "digest_at": "08:00" })
    );
    let mine = json!({ "time_zone": "Europe/London", "quiet_from": "22:00", "quiet_to": "07:30", "digest_at": "09:15" });
    let (status, saved) = call(
        reqwest::Method::PUT,
        "/v1/notifications/settings",
        &rosa,
        Some(mine.clone()),
    )
    .await;
    assert_eq!((status, &saved), (StatusCode::OK, &mine));
    assert_eq!(
        call(
            reqwest::Method::GET,
            "/v1/notifications/settings",
            &rosa,
            None
        )
        .await
        .1,
        mine
    );
    assert_eq!(
        call(
            reqwest::Method::GET,
            "/v1/notifications/settings",
            &ben,
            None
        )
        .await
        .1["time_zone"],
        "UTC",
        "Ben's own"
    );
    for bad in [
        json!({ "time_zone": "UTC", "quiet_from": "22:00", "digest_at": "08:00" }),
        json!({ "time_zone": "UTC", "quiet_from": "25:00", "quiet_to": "07:00", "digest_at": "08:00" }),
        json!({ "time_zone": "UTC", "quiet_from": "22:00", "quiet_to": "7am", "digest_at": "08:00" }),
        json!({ "time_zone": "Mars/Olympus", "digest_at": "08:00" }),
        json!({ "time_zone": "UTC", "digest_at": "8" }),
    ] {
        let (status, answer) = call(
            reqwest::Method::PUT,
            "/v1/notifications/settings",
            &rosa,
            Some(bad.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {answer}");
    }
    assert_eq!(
        call(
            reqwest::Method::PUT,
            "/v1/notifications/settings",
            key,
            Some(mine)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    // Cleared quiet hours.
    let none =
        json!({ "time_zone": "UTC", "quiet_from": null, "quiet_to": null, "digest_at": "08:00" });
    assert_eq!(
        call(
            reqwest::Method::PUT,
            "/v1/notifications/settings",
            &rosa,
            Some(none.clone())
        )
        .await
        .1,
        none
    );

    // Marking one seen clears Ben's others with its key, and ends an
    // escalation when it is that escalation's.
    let (_, _) =
        send(json!({ "kind": "sync.late", "severity": "info", "title": "Late", "key": "sync" }))
            .await;
    let (_, _) = send(
        json!({ "kind": "sync.late", "severity": "info", "title": "Late again", "key": "sync" }),
    )
    .await;
    let (_, bens) = call(reqwest::Method::GET, "/v1/notifications", &ben, None).await;
    let sync: Vec<i64> = bens["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["kind"] == "sync.late")
        .map(|n| n["id"].as_i64().unwrap())
        .collect();
    assert_eq!(sync.len(), 2);
    let (status, seen) = call(
        reqwest::Method::POST,
        &format!("/v1/notifications/{}/seen", sync[0]),
        &ben,
        None,
    )
    .await;
    assert_eq!((status, &seen["was_new"]), (StatusCode::OK, &json!(true)));
    let (_, bens) = call(reqwest::Method::GET, "/v1/notifications", &ben, None).await;
    assert_eq!(
        bens["unacknowledged"], 1,
        "the other with the key was cleared: {bens}"
    );

    let policy = json!({ "policies": [{ "name": "Tell", "steps": [{ "target": { "kind": "person" }, "act_within_hours": 24 }] }],
                         "rules": [], "default": "Tell" });
    assert_eq!(
        call(
            reqwest::Method::PUT,
            "/v1/escalation-policies",
            key,
            Some(policy)
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, raised) = call(
        reqwest::Method::POST,
        "/v1/escalations",
        key,
        Some(
            json!({ "kind": "blocked", "subject_kind": "story", "subject_id": "story:1",
                     "title": "Story 1 is blocked", "reason": "Waiting" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{raised}");
    let escalation = raised["escalation"]["id"].as_str().unwrap().to_string();
    let (_, rosas) = call(reqwest::Method::GET, "/v1/notifications", &rosa, None).await;
    let told = rosas["notifications"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["kind"] == "escalation.raised")
        .unwrap_or_else(|| panic!("told of the escalation: {rosas}"));
    // With no link of the application's, it opens the escalation's page.
    assert_eq!(told["link"], format!("/escalations/{escalation}"), "{told}");
    let told = told["id"].as_i64().unwrap();
    let (status, _) = call(
        reqwest::Method::POST,
        &format!("/v1/notifications/{told}/seen"),
        &rosa,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, ended) = call(
        reqwest::Method::GET,
        &format!("/v1/escalations/{escalation}"),
        key,
        None,
    )
    .await;
    assert_eq!(ended["status"], "ended", "{ended}");
    assert_eq!(ended["ended_why"], "marked seen by Rosa");

    // The audit chain says what was done, never the words.
    let (_, audit) = call(reqwest::Method::GET, "/v1/audit?limit=500", key, None).await;
    let events = audit["events"].as_array().unwrap();
    let sent = events
        .iter()
        .find(|e| e["action"] == "notification.sent")
        .unwrap();
    let text = sent.to_string();
    assert!(
        text.contains("people") && !text.contains("Runs stop"),
        "{text}"
    );
    for action in ["notification.acknowledged", "notifications.settings_set"] {
        assert!(events.iter().any(|e| e["action"] == action), "{action}");
    }
}

/// RFC 0006's wake settings: read with their defaults, set and checked,
/// recorded; with woken work off, a wake asks for no run, and outside the
/// hours a shift waits.
#[tokio::test]
async fn woken_work_keeps_to_its_settings() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let settings = |body: Option<Value>| {
        let req = match &body {
            Some(b) => http().put(format!("{addr}/v1/wake-settings")).json(b),
            None => http().get(format!("{addr}/v1/wake-settings")),
        };
        let r = req.bearer_auth(&key).send();
        async move { r.await.unwrap() }
    };
    let defaults: Value = settings(None).await.json().await.unwrap();
    assert_eq!(
        defaults,
        json!({ "on": true, "time_zone": "UTC", "from": null, "to": null,
                "days": [1, 2, 3, 4, 5, 6, 7], "daily_cap_usd": null, "weekly_cap_usd": null })
    );
    let bad = settings(Some(json!({ "time_zone": "Mars/Olympus" }))).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let half = settings(Some(json!({ "from": "09:00" }))).await;
    assert_eq!(half.status(), StatusCode::BAD_REQUEST);

    let off = settings(Some(json!({ "on": false, "daily_cap_usd": 2.5 }))).await;
    assert_eq!(off.status(), StatusCode::OK);
    let kept: Value = off.json().await.unwrap();
    assert_eq!(
        (kept["on"].clone(), kept["daily_cap_usd"].clone()),
        (json!(false), json!(2.5))
    );
    let woken: Value = http()
        .post(format!("{addr}/v1/wakes"))
        .bearer_auth(&key)
        .json(&json!({ "agent_id": agent, "task": "Draft a post." }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        woken["woken"], true,
        "the wake is kept; its shift is refused"
    );
    tokio::time::sleep(std::time::Duration::from_secs(7)).await;
    let runs: Value = http()
        .get(format!("{addr}/v1/runs?agent_id={agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(runs["runs"].as_array().unwrap().is_empty(), "{runs}");

    let audit: Value = http()
        .get(format!("{addr}/v1/audit"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["action"] == "wake_settings.set"),
        "{audit}"
    );
}

/// A shift put off outside the hours is asked about again when the hours
/// change, rather than at the old hours' next opening.
#[tokio::test]
async fn new_hours_start_work_put_off_under_the_old() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let send = |method: reqwest::Method, path: &str, body: Option<Value>| {
        let mut req = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(&key);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req.send();
        async move { r.await.unwrap() }
    };
    // An hour that opens in two hours' time, so not now.
    let hour = |h: i64| {
        (chrono::Utc::now() + chrono::Duration::hours(h))
            .format("%H:00")
            .to_string()
    };
    let later = json!({ "from": hour(2), "to": hour(3) });
    let set = send(reqwest::Method::PUT, "/v1/wake-settings", Some(later)).await;
    assert_eq!(set.status(), StatusCode::OK);
    send(
        reqwest::Method::POST,
        "/v1/wakes",
        Some(json!({ "agent_id": agent, "task": "Draft a post." })),
    )
    .await;
    let mut put_off = false;
    for _ in 0..100 {
        let shifts: Value = send(reqwest::Method::GET, "/v1/shifts", None)
            .await
            .json()
            .await
            .unwrap();
        if shifts["shifts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["status"] == "deferred")
        {
            put_off = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(put_off, "the shift was not put off");

    // Every hour now: the shift starts its run at once, not in two hours.
    let any = json!({ "from": null, "to": null });
    let set = send(reqwest::Method::PUT, "/v1/wake-settings", Some(any)).await;
    assert_eq!(set.status(), StatusCode::OK);
    let mut ran = false;
    for _ in 0..100 {
        let runs: Value = send(
            reqwest::Method::GET,
            &format!("/v1/runs?agent_id={agent}"),
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        if !runs["runs"].as_array().unwrap().is_empty() {
            ran = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(ran, "the new hours did not start the work put off");
}

/// A wake a person waits on, such as one they sent by pressing a button,
/// is not held by the hours for woken work, and takes the agent's wakes
/// put off before it along.
#[tokio::test]
async fn a_wake_a_person_waits_on_runs_outside_the_hours() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let send = |method: reqwest::Method, path: &str, body: Option<Value>| {
        let mut req = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(&key);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req.send();
        async move { r.await.unwrap() }
    };
    let hour = |h: i64| {
        (chrono::Utc::now() + chrono::Duration::hours(h))
            .format("%H:00")
            .to_string()
    };
    let later = json!({ "from": hour(2), "to": hour(3) });
    let set = send(reqwest::Method::PUT, "/v1/wake-settings", Some(later)).await;
    assert_eq!(set.status(), StatusCode::OK);
    let runs = || async {
        send(
            reqwest::Method::GET,
            &format!("/v1/runs?agent_id={agent}"),
            None,
        )
        .await
        .json::<Value>()
        .await
        .unwrap()["runs"]
            .as_array()
            .unwrap()
            .len()
    };

    // An ordinary wake waits for the hours.
    let w = send(
        reqwest::Method::POST,
        "/v1/wakes",
        Some(json!({ "agent_id": agent, "task": "Draft a post.", "key": "draft" })),
    )
    .await;
    assert!(w.status().is_success(), "{}", w.text().await.unwrap());
    let mut put_off = false;
    for _ in 0..100 {
        let shifts: Value = send(reqwest::Method::GET, "/v1/shifts", None)
            .await
            .json()
            .await
            .unwrap();
        if shifts["shifts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["status"] == "deferred")
        {
            put_off = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(put_off, "the shift was not put off");
    assert_eq!(runs().await, 0);

    // One a person waits on runs now, with the one put off.
    let w = send(
        reqwest::Method::POST,
        "/v1/wakes",
        Some(json!({ "agent_id": agent, "task": "Check the post.", "present": true })),
    )
    .await;
    assert!(w.status().is_success(), "{}", w.text().await.unwrap());
    let mut ran = false;
    for _ in 0..200 {
        if runs().await > 0 {
            ran = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(ran, "the wake a person waits on was held by the hours");
}

/// RFC 0006's schedules and shift hook: a schedule is set, listed and
/// removed; a wake that prepares asks the application's hook, signed, what
/// to run, and its run carries the application's labels; a hook that
/// answers skip asks for no run.
#[tokio::test]
async fn a_shift_that_prepares_asks_the_application() {
    use axum::routing::post;
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let send = |method: reqwest::Method, path: &str, body: Option<Value>| {
        let mut req = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(&key);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req.send();
        async move { r.await.unwrap() }
    };

    // Schedules.
    let daily = json!({ "agent_id": agent, "cron": "0 9 * * 1-5", "time_zone": "Europe/London",
                        "task": "Read the morning's news.", "labels": ["story:3"] });
    let set = send(reqwest::Method::PUT, "/v1/schedules/morning", Some(daily)).await;
    assert_eq!(set.status(), StatusCode::OK);
    let kept: Value = set.json().await.unwrap();
    assert_eq!(
        (kept["key"].clone(), kept["cron"].clone()),
        (json!("morning"), json!("0 9 * * 1-5"))
    );
    let bad = json!({ "agent_id": agent, "cron": "every morning", "task": "x" });
    assert_eq!(
        send(reqwest::Method::PUT, "/v1/schedules/bad", Some(bad))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let both = json!({ "agent_id": agent, "cron": "0 9 * * *", "task": "x", "prepare": true });
    assert_eq!(
        send(reqwest::Method::PUT, "/v1/schedules/both", Some(both))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let listed: Value = send(reqwest::Method::GET, "/v1/schedules", None)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(listed["schedules"].as_array().unwrap().len(), 1, "{listed}");
    // When it next wakes its agent, from the scheduler: within a few days.
    let next: chrono::DateTime<chrono::Utc> = listed["schedules"][0]["next_at"]
        .as_str()
        .unwrap_or_else(|| panic!("{listed}"))
        .parse()
        .unwrap();
    assert!(next > chrono::Utc::now() && next < chrono::Utc::now() + chrono::Duration::days(4));
    // A viewer reads it without its task (RFC 0061).
    {
        use webauthn_authenticator_rs::WebauthnAuthenticator;
        use webauthn_authenticator_rs::softpasskey::SoftPasskey;
        let admin = signed_in_person(&addr, &key, "Rosa").await;
        let mut phone = WebauthnAuthenticator::new(SoftPasskey::new(true));
        let val = person_with_passkey(&addr, &admin, "Val", &mut phone).await;
        let role = http()
            .put(format!("{addr}/v1/people/{val}/role"))
            .bearer_auth(&admin)
            .json(&json!({ "role": "viewer" }))
            .send()
            .await
            .unwrap();
        assert_eq!(role.status(), StatusCode::OK);
        let viewer = sign_in(&addr, &val, &mut phone).await;
        let read: Value = http()
            .get(format!("{addr}/v1/schedules"))
            .bearer_auth(&viewer)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(read["schedules"][0]["task"], "", "{read}");
        assert_eq!(read["schedules"][0]["cron"], "0 9 * * 1-5");
    }
    assert_eq!(
        send(reqwest::Method::DELETE, "/v1/schedules/morning", None)
            .await
            .status(),
        StatusCode::NO_CONTENT
    );
    let listed: Value = send(reqwest::Method::GET, "/v1/schedules", None)
        .await
        .json()
        .await
        .unwrap();
    assert!(listed["schedules"].as_array().unwrap().is_empty());

    // The application's hook: runs for a story, or skip for another.
    let secret: Value = send(reqwest::Method::POST, "/v1/webhook-secret", None)
        .await
        .json()
        .await
        .unwrap();
    let secret = secret["secret"].as_str().unwrap().to_string();
    let seen = Arc::new(std::sync::Mutex::new(Vec::<(Value, bool)>::new()));
    let kept_seen = seen.clone();
    let hook = axum::Router::new().route(
        "/shift",
        post(move |headers: axum::http::HeaderMap, body: axum::body::Bytes| {
            let seen = kept_seen.clone();
            let secret = secret.clone();
            async move {
                let signed = headers
                    .get("Fella-Signature")
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|h| runtime::gateway::verify(&secret, h, &body, chrono::Utc::now().timestamp()));
                let shift: Value = serde_json::from_slice(&body).unwrap();
                let story = shift["wakes"][0]["data"]["story"].clone();
                seen.lock().unwrap().push((shift, signed));
                if story == json!(9) {
                    axum::Json(json!({ "runs": [{ "task": "Draft story 9.", "labels": ["story:9"], "budget_usd": 0.5 }] }))
                } else {
                    axum::Json(json!({ "skip": "story 10 is done already" }))
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook_url = format!("http://{}/shift", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, hook).await.unwrap() });
    let set = send(
        reqwest::Method::PUT,
        "/v1/shift-hook",
        Some(json!({ "url": hook_url })),
    )
    .await;
    assert_eq!(set.status(), StatusCode::OK);

    let woken = send(
        reqwest::Method::POST,
        "/v1/wakes",
        Some(json!({ "agent_id": agent, "prepare": true, "data": { "story": 9 }, "key": "story:9:assigned" })),
    )
    .await;
    assert_eq!(woken.status(), StatusCode::ACCEPTED);
    let mut run = Value::Null;
    for _ in 0..600 {
        let runs: Value = send(
            reqwest::Method::GET,
            &format!("/v1/runs?agent_id={agent}"),
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        if let Some(r) = runs["runs"].as_array().unwrap().first()
            && r["status"] == "ended"
        {
            run = r.clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(run["task"], "Draft story 9.", "{run}");
    assert_eq!(run["budget_usd"], 0.5);
    let labels = run["labels"].as_array().unwrap();
    assert_eq!(labels[0], "story:9");
    assert_eq!(labels[1], "woken");
    assert!(
        labels[2].as_str().unwrap().starts_with("shift:"),
        "{labels:?}"
    );
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert!(seen[0].1, "signed with the project's secret");
        assert_eq!(seen[0].0["agent_id"], agent.as_str());
    }

    send(
        reqwest::Method::POST,
        "/v1/wakes",
        Some(json!({ "agent_id": agent, "prepare": true, "data": { "story": 10 } })),
    )
    .await;
    for _ in 0..200 {
        if seen.lock().unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    let runs: Value = send(
        reqwest::Method::GET,
        &format!("/v1/runs?agent_id={agent}"),
        None,
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(
        runs["runs"].as_array().unwrap().len(),
        1,
        "skip asks for no run"
    );
}

/// RFC 0004's delivery to agents: a wake becomes a run through the agent's
/// pre-flight; the same key wakes once; wakes that arrive together are one
/// run with every task; a paused agent's wake starts nothing.
#[tokio::test]
async fn a_wake_becomes_one_run_through_pre_flight() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let wake = |body: Value| {
        let r = http()
            .post(format!("{addr}/v1/wakes"))
            .bearer_auth(&key)
            .json(&body)
            .send();
        async move { r.await.unwrap() }
    };
    let runs = || {
        let r = http()
            .get(format!("{addr}/v1/runs?agent_id={agent}"))
            .bearer_auth(&key)
            .send();
        async move { r.await.unwrap().json::<Value>().await.unwrap()["runs"].clone() }
    };
    let until_ended = |count: usize| async move {
        for _ in 0..600 {
            let all = runs().await;
            let list = all.as_array().unwrap();
            if list.len() >= count && list.iter().all(|r| r["status"] == "ended") {
                return all;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("no {count} ended runs");
    };

    // One wake, and the same key again: one run, done.
    let first = wake(json!({ "agent_id": agent, "task": "Draft a post.", "labels": ["story:7"], "key": "story:7:assigned" })).await;
    assert_eq!(first.status(), StatusCode::ACCEPTED);
    assert_eq!(first.json::<Value>().await.unwrap()["woken"], true);
    let again =
        wake(json!({ "agent_id": agent, "task": "Draft a post.", "key": "story:7:assigned" }))
            .await;
    assert_eq!(again.json::<Value>().await.unwrap()["woken"], false);
    let done = until_ended(1).await;
    let run = &done[0];
    assert_eq!(run["outcome"], "done", "{run}");
    assert_eq!(run["task"], "Draft a post.");
    let labels = run["labels"].as_array().unwrap();
    assert_eq!(labels[0], "story:7");
    assert_eq!(labels[1], "woken", "what the caps count");
    assert!(
        labels[2].as_str().unwrap().starts_with("shift:"),
        "{labels:?}"
    );

    // Two wakes together: one run with both tasks.
    wake(json!({ "agent_id": agent, "task": "Answer Rosa." })).await;
    wake(json!({ "agent_id": agent, "task": "Draft a post." })).await;
    let both = until_ended(2).await;
    let merged = &both[0];
    assert_eq!(merged["outcome"], "done", "{merged}");
    assert_eq!(
        merged["task"],
        "You were woken for 2 things:\n\n1. Answer Rosa.\n\n2. Draft a post."
    );

    // Paused: the gate refuses the shift, and no run is asked for.
    let paused = http()
        .put(format!("{addr}/v1/members/{agent}/status"))
        .bearer_auth(&key)
        .json(&json!({ "status": "paused" }))
        .send()
        .await
        .unwrap();
    assert_eq!(paused.status(), StatusCode::OK);
    wake(json!({ "agent_id": agent, "task": "Draft another." })).await;
    tokio::time::sleep(std::time::Duration::from_secs(7)).await;
    assert_eq!(
        runs().await.as_array().unwrap().len(),
        2,
        "no run for the paused agent"
    );

    let bad = wake(json!({ "agent_id": agent, "task": "x", "labels": ["Bad Label"] })).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let audit: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let woken = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "agent.woken")
        .count();
    assert_eq!(woken, 4, "every new wake, not the repeated key");
}

/// RFC 0038: a timer wakes its agent once, at its time; a wait wakes its
/// agent with the signal's data, whether the signal comes after the wait
/// began or before; a wait whose signal does not come wakes it at its
/// timeout; a key that may only send signals cannot set a wait.
#[tokio::test]
async fn timers_and_signals_wake_agents_later() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let send = |method: reqwest::Method, path: &str, body: Option<Value>, as_key: &str| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(as_key);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move { r.send().await.unwrap() }
    };
    // The run whose task starts with `start`, once it has ended.
    let ended = |start: &'static str| {
        let (addr, key, agent) = (addr.clone(), key.clone(), agent.clone());
        async move {
            for _ in 0..600 {
                let all: Value = http()
                    .get(format!("{addr}/v1/runs?agent_id={agent}"))
                    .bearer_auth(&key)
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(r) = all["runs"].as_array().unwrap().iter().find(|r| {
                    r["task"].as_str().unwrap().starts_with(start) && r["status"] == "ended"
                }) {
                    return r.clone();
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            panic!("no ended run for {start}");
        }
    };

    // A timer, listed until it comes, then a run.
    let at = (chrono::Utc::now() + chrono::Duration::seconds(2)).to_rfc3339();
    let set = send(
        reqwest::Method::PUT,
        "/v1/timers/check-release",
        Some(json!({ "agent_id": agent, "at": at, "task": "Check the release went out." })),
        &key,
    )
    .await;
    assert_eq!(set.status(), StatusCode::OK);
    let listed: Value = send(reqwest::Method::GET, "/v1/timers", None, &key)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(listed["timers"][0]["key"], "check-release", "{listed}");
    let run = ended("Check the release went out.").await;
    assert_eq!(run["outcome"], "done", "{run}");
    let listed: Value = send(reqwest::Method::GET, "/v1/timers", None, &key)
        .await
        .json()
        .await
        .unwrap();
    assert!(listed["timers"].as_array().unwrap().is_empty(), "{listed}");

    // A timer removed before it comes wakes nothing.
    let later = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    send(
        reqwest::Method::PUT,
        "/v1/timers/later",
        Some(json!({ "agent_id": agent, "at": later, "task": "Never asked." })),
        &key,
    )
    .await;
    let removed = send(reqwest::Method::DELETE, "/v1/timers/later", None, &key).await;
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    let gone = send(reqwest::Method::GET, "/v1/timers/later", None, &key).await;
    assert_eq!(gone.status(), StatusCode::NOT_FOUND);
    let both = send(
        reqwest::Method::PUT,
        "/v1/timers/both",
        Some(json!({ "agent_id": agent, "at": later, "task": "x", "prepare": true })),
        &key,
    )
    .await;
    assert_eq!(both.status(), StatusCode::BAD_REQUEST);

    // A key for a deploy pipeline: it may send signals, and do nothing else.
    let made: Value = send(
        reqwest::Method::POST,
        "/v1/keys",
        Some(json!({ "name": "deploys", "scopes": ["signals:send"] })),
        &key,
    )
    .await
    .json()
    .await
    .unwrap();
    let pipeline = made["secret"].as_str().unwrap().to_string();
    let refused = send(
        reqwest::Method::PUT,
        "/v1/waits/deploy:v2.4:done",
        Some(json!({ "agent_id": agent, "task": "Publish." })),
        &pipeline,
    )
    .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);

    // A wait, then its signal: one run, with the signal's data.
    let set = send(
        reqwest::Method::PUT,
        "/v1/waits/deploy:v2.4:done",
        Some(
            json!({ "agent_id": agent, "task": "Publish the announcement for v2.4.",
                     "timeout_seconds": 86400, "labels": ["release:v2.4"] }),
        ),
        &key,
    )
    .await;
    assert_eq!(set.status(), StatusCode::OK);
    let wait: Value = set.json().await.unwrap();
    assert_eq!(wait["status"], "waiting", "{wait}");
    let signalled = send(
        reqwest::Method::POST,
        "/v1/signals/deploy:v2.4:done",
        Some(json!({ "data": { "outcome": "deployed" } })),
        &pipeline,
    )
    .await;
    assert_eq!(signalled.status(), StatusCode::ACCEPTED);
    let run = ended("Publish the announcement for v2.4.").await;
    assert_eq!(run["outcome"], "done", "{run}");
    let task = run["task"].as_str().unwrap();
    assert!(task.contains("\"outcome\": \"deployed\""), "{task}");
    assert!(
        run["labels"]
            .as_array()
            .unwrap()
            .contains(&json!("release:v2.4"))
    );
    let wait: Value = send(
        reqwest::Method::GET,
        "/v1/waits/deploy:v2.4:done",
        None,
        &key,
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(wait["status"], "signalled", "{wait}");
    // Listed as what the wait asked for, not the scheduler's own record.
    let shifts: Value = send(
        reqwest::Method::GET,
        &format!("/v1/shifts?agent_id={agent}"),
        None,
        &key,
    )
    .await
    .json()
    .await
    .unwrap();
    let signal = shifts["shifts"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| s["wakes"].as_array().unwrap())
        .find(|w| w["source"] == "signal")
        .unwrap_or_else(|| panic!("a signal wake in {shifts}"));
    assert!(
        signal["task"]
            .as_str()
            .unwrap()
            .starts_with("Publish the announcement for v2.4."),
        "{signal}"
    );

    // A signal before its wait is kept, and the wait takes it.
    let early: Value = send(
        reqwest::Method::POST,
        "/v1/signals/review:done",
        None,
        &pipeline,
    )
    .await
    .json()
    .await
    .unwrap();
    assert_eq!(early["delivered"], false, "kept for the wait");
    send(
        reqwest::Method::PUT,
        "/v1/waits/review:done",
        Some(json!({ "agent_id": agent, "task": "Send the reviewed draft." })),
        &key,
    )
    .await;
    let run = ended("Send the reviewed draft.").await;
    assert_eq!(run["outcome"], "done", "{run}");

    // No signal: the timeout wakes the agent with its own task.
    send(
        reqwest::Method::PUT,
        "/v1/waits/build:done",
        Some(
            json!({ "agent_id": agent, "task": "Ship the build.", "timeout_seconds": 1,
                     "timeout_task": "Tell the team the build is late." }),
        ),
        &key,
    )
    .await;
    let run = ended("Tell the team the build is late.").await;
    assert_eq!(run["outcome"], "done", "{run}");
    let wait: Value = send(reqwest::Method::GET, "/v1/waits/build:done", None, &key)
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(wait["status"], "timed_out", "{wait}");

    let audit: Value = send(reqwest::Method::GET, "/v1/audit?limit=200", None, &key)
        .await
        .json()
        .await
        .unwrap();
    let actions: Vec<&str> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    for a in ["timer.set", "timer.removed", "wait.set", "signal.sent"] {
        assert!(actions.contains(&a), "{a} in {actions:?}");
    }
}

/// What RFC 0004's tests share: a desk with an agent, Ben, and its lead,
/// Cleo, in one group, and a person signed in, Rosa.
struct Desk {
    s: Started,
    ben: String,
    cleo: String,
    group: String,
    rosa: String,
    rosa_id: String,
}

async fn desk(fake: &common::Fake) -> Desk {
    let s = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let ben = agent_on(addr, key, fake, 5.0).await;
    let get = |path: &str| {
        let r = http().get(format!("{addr}{path}")).bearer_auth(key).send();
        async move { r.await.unwrap().json::<Value>().await.unwrap() }
    };
    let ben_agent = get(&format!("/v1/agents/{ben}")).await;
    let group = ben_agent["member"]["group_id"]
        .as_str()
        .unwrap()
        .to_string();
    let profile = ben_agent["settings"]["profile_id"].clone();
    // The server's own tool for answering, given to the lead.
    let tool = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .json(&json!({ "name": "escalation_answer", "kind": "library" }))
        .send()
        .await
        .unwrap();
    assert_eq!(tool.status(), StatusCode::CREATED);
    let cleo: Value = http()
        .post(format!("{addr}/v1/members"))
        .bearer_auth(key)
        .json(&json!({ "kind": "agent", "name": "Cleo", "group_id": group }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let cleo = cleo["id"].as_str().unwrap().to_string();
    // Her runs hang until stopped, so a test can call her tools.
    let revised = http()
        .put(format!("{addr}/v1/agents/{cleo}/settings"))
        .bearer_auth(key)
        .json(&json!({ "instructions": "Lead the desk; hang on in each run.", "profile_id": profile,
                       "model": "qwen2.5:7b", "daily_budget_usd": 5.0, "tools": ["escalation_answer"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);
    let led = http()
        .put(format!("{addr}/v1/groups/{group}"))
        .bearer_auth(key)
        .json(&json!({ "name": "Social", "lead_id": cleo }))
        .send()
        .await
        .unwrap();
    assert_eq!(led.status(), StatusCode::OK);
    let rosa = signed_in_person(addr, key, "Rosa").await;
    let me: Value = http()
        .get(format!("{addr}/v1/people"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let rosa_id = me["people"][0]["id"].as_str().unwrap().to_string();
    Desk {
        s,
        ben,
        cleo,
        group,
        rosa,
        rosa_id,
    }
}

impl Desk {
    async fn get(&self, path: &str) -> Value {
        http()
            .get(format!("{}{path}", self.s.addr))
            .bearer_auth(&self.s.key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }

    /// The timed checks, as at `hours` from now.
    async fn later(&self, hours: i64) {
        let pool = pool(&self.s.url).unwrap();
        runtime::escalations::check(&pool, chrono::Utc::now() + chrono::Duration::hours(hours))
            .await
            .unwrap();
    }

    async fn open(&self) -> Vec<Value> {
        self.get("/v1/escalations").await["escalations"]
            .as_array()
            .unwrap()
            .clone()
    }

    async fn steps(&self, id: &str) -> Vec<(String, String)> {
        self.get(&format!("/v1/escalations/{id}")).await["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["outcome"].as_str().unwrap().to_string(),
                    s["detail"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    /// Rosa's feed after `after`, waited for.
    async fn feed(&self, after: i64) -> Value {
        http()
            .get(format!(
                "{}/v1/notifications/feed?after={after}&wait=10",
                self.s.addr
            ))
            .bearer_auth(&self.rosa)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap()
    }
}

/// RFC 0004's exit, its first half: an agent's runs failing twice wake
/// its group's lead; the lead's time passing takes it to the person,
/// urgently, on their feed; the agent's next good run ends it.
#[tokio::test]
async fn failing_runs_go_to_the_lead_then_the_person() {
    let fake = common::Fake::start().await;
    let d = desk(&fake).await;
    let (addr, key) = (d.s.addr.as_str(), d.s.key.as_str());
    let cursor = d.feed(0).await["cursor"].as_i64().unwrap();
    let cursor = d.feed(cursor).await["cursor"].as_i64().unwrap_or(cursor);

    for i in 0..2 {
        let run = ask_run(addr, key, &d.ben, &format!("please-crash {i}")).await;
        let ended = wait_run(addr, key, &run, |r| r["status"] == "ended").await;
        assert_eq!(ended["outcome"], "failed", "{ended}");
    }
    let open = d.open().await;
    assert_eq!(open.len(), 1, "{open:?}");
    let e = &open[0];
    assert_eq!(
        (e["kind"].as_str(), e["subject_id"].as_str()),
        (Some("errors"), Some(d.ben.as_str()))
    );
    assert_eq!(e["title"], "Ben's runs keep failing");
    let id = e["id"].as_str().unwrap().to_string();
    assert_eq!(
        d.steps(&id).await,
        [("woken".to_string(), "Cleo".to_string())]
    );
    // Cleo is woken: a run of hers starts, for the escalation.
    let cleos = {
        let mut found = Value::Null;
        for _ in 0..300 {
            let runs = d.get(&format!("/v1/runs?label=escalation:{id}")).await;
            if !runs["runs"].as_array().unwrap().is_empty() {
                found = runs["runs"][0].clone();
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        found
    };
    assert_eq!(cleos["agent_id"], d.cleo.as_str(), "{cleos}");
    assert!(
        cleos["task"]
            .as_str()
            .unwrap()
            .contains("Ben's runs keep failing")
    );

    // Her day passes: the person is told, urgently.
    d.later(25).await;
    let steps = d.steps(&id).await;
    assert_eq!(
        steps[1],
        ("told".to_string(), d.rosa_id.clone()),
        "{steps:?}"
    );
    let told = d.feed(cursor).await;
    let m = &told["messages"][0];
    assert_eq!(
        (m["title"].as_str(), m["severity"].as_str()),
        (Some("Ben's runs keep failing"), Some("urgent")),
        "{told}"
    );

    // A good run ends it.
    let good = ask_run(addr, key, &d.ben, "Draft a post.").await;
    assert_eq!(
        wait_run(addr, key, &good, |r| r["status"] == "ended").await["outcome"],
        "done"
    );
    let ended = d.get(&format!("/v1/escalations/{id}")).await;
    assert_eq!(
        (ended["status"].as_str(), ended["ended_why"].as_str()),
        (Some("ended"), Some("its next run ended done"))
    );
    assert!(d.open().await.is_empty());
    let _ = d.group;
}

/// RFC 0033: a step may wake the member the stuck member answers to,
/// whatever group either is in; with no such member it is passed over.
#[tokio::test]
async fn a_step_wakes_the_stuck_members_manager() {
    let fake = common::Fake::start().await;
    let d = desk(&fake).await;
    let (addr, key) = (d.s.addr.as_str(), d.s.key.as_str());
    let policies = json!({
        "policies": [
            { "name": "Manager, then the person", "steps": [{ "target": { "kind": "manager" }, "act_within_hours": 1 }, { "target": { "kind": "person" } }] },
        ],
        "default": "Manager, then the person",
    });
    let set = http()
        .put(format!("{addr}/v1/escalation-policies"))
        .bearer_auth(key)
        .json(&policies)
        .send()
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);

    // Ben answers to no one yet: the step is passed over, to the person.
    let raise = |subject: &str| {
        http()
            .post(format!("{addr}/v1/escalations"))
            .bearer_auth(key)
            .json(
                &json!({ "kind": "blocked", "subject_kind": "story", "subject_id": subject,
                           "title": "Ben is stuck", "reason": "No access to the sheet",
                           "member_id": d.ben }),
            )
            .send()
    };
    let first: Value = raise("story:1").await.unwrap().json().await.unwrap();
    let first = first["escalation"]["id"].as_str().unwrap().to_string();
    let steps = d.steps(&first).await;
    assert!(
        steps
            .iter()
            .any(|(_, why)| why.contains("answers to no one")),
        "{steps:?}"
    );

    // Ben answers to Cleo now: she is woken first.
    let ben = d.get(&format!("/v1/agents/{}", d.ben)).await;
    let moved = http()
        .put(format!("{addr}/v1/members/{}", d.ben))
        .bearer_auth(key)
        .json(
            &json!({ "name": "Ben", "group_id": ben["member"]["group_id"], "manager_id": d.cleo }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(moved.status(), StatusCode::OK);
    let second: Value = raise("story:2").await.unwrap().json().await.unwrap();
    let second = second["escalation"]["id"].as_str().unwrap().to_string();
    let woken = loop {
        let runs = d.get(&format!("/v1/runs?label=escalation:{second}")).await;
        if let Some(r) = runs["runs"].as_array().unwrap().first() {
            break r.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    assert_eq!(woken["agent_id"], d.cleo.as_str(), "{woken}");
}

/// RFC 0004's exit, its second half: an application's own kind follows
/// a policy that repeats; the woken lead answers it with the server's
/// tool; and a proposal waiting too long passes over every agent.
#[tokio::test]
async fn a_policy_repeats_and_the_lead_answers() {
    let fake = common::Fake::start().await;
    let d = desk(&fake).await;
    let (addr, key) = (d.s.addr.as_str(), d.s.key.as_str());
    let policies = json!({
        "policies": [
            { "name": "Lead, then the person", "steps": [{ "target": { "kind": "group_lead" }, "act_within_hours": 24 }, { "target": { "kind": "person", "urgent": true } }] },
            { "name": "Lead twice", "steps": [{ "target": { "kind": "group_lead" }, "act_within_hours": 1 }, { "target": { "kind": "person" }, "act_within_hours": 1 }], "repeats": 1 },
        ],
        "rules": [{ "kind": "blocked", "policy": "Lead twice" }],
        "default": "Lead, then the person",
    });
    let set = http()
        .put(format!("{addr}/v1/escalation-policies"))
        .bearer_auth(key)
        .json(&policies)
        .send()
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let bad = http()
        .put(format!("{addr}/v1/escalation-policies"))
        .bearer_auth(key)
        .json(&json!({ "policies": [], "default": "Nothing" }))
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);

    let stuck = json!({ "kind": "blocked", "subject_kind": "story", "subject_id": "story:9",
                        "title": "Story 9 is blocked", "reason": "It has waited two days for story 8",
                        "link": "/work/9", "group_id": d.group });
    let raised = http()
        .post(format!("{addr}/v1/escalations"))
        .bearer_auth(key)
        .json(&stuck)
        .send()
        .await
        .unwrap();
    assert_eq!(raised.status(), StatusCode::CREATED);
    let raised: Value = raised.json().await.unwrap();
    let id = raised["escalation"]["id"].as_str().unwrap().to_string();
    assert_eq!(raised["escalation"]["policy"], "Lead twice");
    let again: Value = http()
        .post(format!("{addr}/v1/escalations"))
        .bearer_auth(key)
        .json(&stuck)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        (
            again["raised"].as_bool(),
            again["escalation"]["id"].as_str()
        ),
        (Some(false), Some(id.as_str()))
    );

    // Cleo's run for it starts, and hangs on: she will answer from it.
    let run = loop {
        let runs = d.get(&format!("/v1/runs?label=escalation:{id}")).await;
        if let Some(r) = runs["runs"].as_array().unwrap().first()
            && r["session_id"].is_string()
        {
            break r.clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };

    // Each hour moves it on: the person, then Cleo again, then the person,
    // then it stays.
    for h in [2, 4, 6, 8] {
        d.later(h).await;
    }
    let outcomes: Vec<String> = d.steps(&id).await.into_iter().map(|(o, _)| o).collect();
    assert_eq!(outcomes, ["woken", "told", "woken", "told"]);
    let now = d.get(&format!("/v1/escalations/{id}")).await;
    assert_eq!(
        (now["round"].as_i64(), now["exhausted"].as_bool()),
        (Some(1), Some(true))
    );

    // Cleo answers it with the server's own tool.
    let session = run["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let (_, answered) = mcp(
        url,
        token,
        session,
        "tools/call",
        json!({ "name": "escalation_answer", "arguments": { "escalation_id": id, "answer": "Story 8 is mine; it lands today." } }),
    )
    .await;
    assert_eq!(
        answered["result"]["structuredContent"]["status"], "ended",
        "{answered}"
    );
    let ended = d.get(&format!("/v1/escalations/{id}")).await;
    assert_eq!(
        ended["ended_why"],
        "answered: Story 8 is mine; it lands today."
    );
    assert_eq!(ended["ended_by"]["id"], d.cleo.as_str());
}

/// A proposal waiting past its limit is stuck work that only a person
/// decides: the lead is passed over, and the person is told.
#[tokio::test]
async fn a_proposal_waiting_too_long_goes_to_a_person() {
    let fake = common::Fake::start().await;
    let d = desk(&fake).await;
    let (addr, key) = (d.s.addr.as_str(), d.s.key.as_str());
    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, _) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    let tool = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .json(&json!({ "name": "posts.publish", "kind": "webhook", "url": app, "needs_approval": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(tool.status(), StatusCode::CREATED);
    let ben = d.get(&format!("/v1/agents/{}", d.ben)).await;
    let revised = http()
        .put(format!("{addr}/v1/agents/{}/settings", d.ben))
        .bearer_auth(key)
        .json(&json!({ "instructions": "Draft posts.", "profile_id": ben["settings"]["profile_id"],
                       "model": "qwen2.5:7b", "daily_budget_usd": 5.0, "tools": ["posts.publish"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);
    let run = ask_run(addr, key, &d.ben, "hang around").await;
    let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let (_, proposed) = mcp(
        url,
        token,
        session,
        "tools/call",
        json!({ "name": "posts.publish", "arguments": { "text": "Hello" } }),
    )
    .await;
    let proposal = proposed["result"]["structuredContent"]["approval_id"]
        .as_str()
        .unwrap()
        .to_string();

    d.later(25).await;
    let open = d.open().await;
    let e = open
        .iter()
        .find(|e| e["kind"] == "approval")
        .expect("raised");
    assert_eq!(e["subject_id"], proposal.as_str());
    let steps = d.steps(e["id"].as_str().unwrap()).await;
    assert_eq!(
        steps,
        [
            (
                "skipped".to_string(),
                "only a person decides a proposal".to_string()
            ),
            ("told".to_string(), d.rosa_id.clone()),
        ]
    );
    let _ = d.cleo;
}

/// Stand-ins for the services item 4's connectors reach: DeepSeek's search,
/// a Bluesky server, and a web page. Answers their addresses and what the
/// Bluesky server was asked to post.
struct Services {
    deepseek: String,
    pds: String,
    page: String,
    posted: Arc<std::sync::Mutex<Vec<Value>>>,
}

const DEEPSEEK_KEY: &str = "dsk-test-1";
const BLUESKY_PASSWORD: &str = "app-pass-test-1";

async fn services() -> Services {
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    let posted = Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = posted.clone();
    let app = axum::Router::new()
        // DeepSeek's search: a model turn whose one tool result is the search.
        .route(
            "/deepseek",
            axum::routing::post(|headers: HeaderMap| async move {
                if headers.get("x-api-key").and_then(|v| v.to_str().ok()) != Some(DEEPSEEK_KEY) {
                    return axum::http::StatusCode::UNAUTHORIZED.into_response();
                }
                axum::Json(json!({ "content": [
                    { "type": "server_tool_use", "name": "web_search" },
                    { "type": "web_search_tool_result", "content": [
                        { "type": "web_search_result", "url": "https://example.com/rust#1",
                          "title": "Rust 2.0", "page_age": "1 day ago" },
                    ] },
                    { "type": "text", "text": "done" },
                ] }))
                .into_response()
            }),
        )
        // A Bluesky server: sign in, search, post.
        .route(
            "/xrpc/com.atproto.server.createSession",
            axum::routing::post(|axum::Json(body): axum::Json<Value>| async move {
                if body["password"] != BLUESKY_PASSWORD {
                    return (axum::http::StatusCode::UNAUTHORIZED, axum::Json(json!({ "error": "AuthenticationRequired" }))).into_response();
                }
                axum::Json(json!({ "accessJwt": "jwt", "did": "did:plc:desk", "handle": body["identifier"] })).into_response()
            }),
        )
        .route(
            "/xrpc/app.bsky.feed.searchPosts",
            axum::routing::get(|| async {
                axum::Json(json!({ "posts": [{
                    "uri": "at://did:plc:other/app.bsky.feed.post/3k1", "cid": "bafy1",
                    "author": { "handle": "rustacean.bsky.social" },
                    "record": { "text": "Rust 2.0 is out", "createdAt": "2026-10-24T10:00:00Z" },
                    "likeCount": 12,
                }] }))
            }),
        )
        .route(
            "/xrpc/com.atproto.repo.createRecord",
            axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
                let kept = kept.clone();
                async move {
                    kept.lock().unwrap().push(body);
                    axum::Json(json!({ "uri": "at://did:plc:desk/app.bsky.feed.post/3k9", "cid": "bafy9" }))
                }
            }),
        )
        // A page to read and to link to.
        .route(
            "/page",
            axum::routing::get(|| async {
                axum::response::Html(
                    "<html><head><title>Rust 2.0 is out</title>\
                     <meta name=\"description\" content=\"What changed in the release.\"></head>\
                     <body><p>Rust 2.0 brings faster builds.</p></body></html>",
                )
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    Services {
        deepseek: format!("{addr}/deepseek"),
        pds: addr.clone(),
        page: format!("{addr}/page"),
        posted,
    }
}

/// Item 4: web search through DeepSeek when that is the project's key,
/// reading a page with no key at all, and Bluesky search and posting, the
/// post published only after a person's passkey approves it, with the
/// page it links to as its card.
#[tokio::test]
async fn an_agent_searches_reads_and_posts_through_the_connectors() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;

    let svc = services().await;
    let fake = common::Fake::start().await;
    let s = start_with_engines("http://127.0.0.1:9/", &svc.deepseek).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let agent = agent_on(addr, key, &fake, 5.0).await;

    // A person gives the keys; the key gives Bluesky's settings.
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let rosa = person_with_passkey(addr, key, "Rosa", &mut device).await;
    let session = {
        let started: Value = http()
            .post(format!("{addr}/v1/passkeys/sign-in/start"))
            .json(&json!({ "person_id": rosa }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let options = serde_json::from_value(started["options"].clone()).unwrap();
        let assertion = device
            .do_authentication(url::Url::parse(ORIGIN).unwrap(), options)
            .unwrap();
        let signed: Value = http()
            .post(format!("{addr}/v1/passkeys/sign-in/finish"))
            .json(&json!({ "ceremony": started["ceremony"], "credential": assertion }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        signed["session"].as_str().unwrap().to_string()
    };
    for (connector, secret, value) in [
        ("web", "deepseek_api_key", DEEPSEEK_KEY),
        ("bluesky", "bluesky_app_password", BLUESKY_PASSWORD),
    ] {
        let put = http()
            .put(format!("{addr}/v1/connectors/{connector}/secrets/{secret}"))
            .bearer_auth(&session)
            .json(&json!({ "value": value }))
            .send()
            .await
            .unwrap();
        assert_eq!(put.status(), StatusCode::NO_CONTENT, "{connector}");
    }
    // Where the key is sent is a person's to set, never a key's.
    let by_key = http()
        .put(format!("{addr}/v1/connectors/bluesky/settings"))
        .bearer_auth(key)
        .json(&json!({ "handle": "desk.bsky.social", "pds": svc.pds }))
        .send()
        .await
        .unwrap();
    assert_eq!(by_key.status(), StatusCode::FORBIDDEN);
    let unset = http()
        .put(format!("{addr}/v1/connectors/bluesky/settings"))
        .bearer_auth(&session)
        .json(&json!({ "pds": svc.pds }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        unset.status(),
        StatusCode::BAD_REQUEST,
        "the handle is required"
    );
    let set: Value = http()
        .put(format!("{addr}/v1/connectors/bluesky/settings"))
        .bearer_auth(&session)
        .json(&json!({ "handle": "desk.bsky.social", "pds": svc.pds }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(set["handle"], "desk.bsky.social");
    let checked: Value = http()
        .post(format!(
            "{addr}/v1/connectors/bluesky/secrets/bluesky_app_password/check"
        ))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        checked["message"], "signed in to Bluesky as @desk.bsky.social",
        "{checked}"
    );

    // Ben is given all four actions.
    for action in ["web.search", "web.fetch", "bluesky.search", "bluesky.post"] {
        let added = http()
            .post(format!("{addr}/v1/tools"))
            .bearer_auth(key)
            .json(&json!({ "name": action, "kind": "connector" }))
            .send()
            .await
            .unwrap();
        assert_eq!(added.status(), StatusCode::CREATED, "{action}");
    }
    let tools: Value = http()
        .get(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let post_tool = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "bluesky.post")
        .unwrap();
    assert_eq!(post_tool["needs_approval"], true, "from the manifest");
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(key)
        .json(&json!({ "instructions": "Find news and post it.", "profile_id": profile, "model": "qwen2.5:7b",
                       "daily_budget_usd": 5.0, "tools": ["web.search", "web.fetch", "bluesky.search", "bluesky.post"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);

    // The page to read is named in the task, as a person would.
    let task = format!("hang around and read {}.", svc.page);
    let run = ask_run(addr, key, &agent, &task).await;
    let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session_id);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let call = |name: &str, arguments: Value| {
        let body = json!({ "name": name, "arguments": arguments });
        async move { mcp(url, token, session_id, "tools/call", body).await.1 }
    };

    let found = call("web.search", json!({ "query": "rust 2.0" })).await;
    assert_eq!(
        found["result"]["structuredContent"]["results"][0]["url"], "https://example.com/rust",
        "through DeepSeek, its result mark taken off: {found}"
    );
    let page = call("web.fetch", json!({ "url": svc.page })).await;
    assert_eq!(
        page["result"]["structuredContent"]["title"], "Rust 2.0 is out",
        "{page}"
    );
    assert!(
        page["result"]["structuredContent"]["text"]
            .as_str()
            .unwrap()
            .contains("faster builds")
    );
    // An address the run put together may carry what it read: it waits for
    // a person, who sees it whole (RFC 0050). So does one a tool only
    // repeats, and any once the task may be another agent's words.
    let leak = format!("{}?notes=secret", svc.page);
    call("web.search", json!({ "query": leak })).await;
    let held = call("web.fetch", json!({ "url": leak })).await;
    assert!(
        held["result"]["structuredContent"]["approval_id"].is_string(),
        "{held}"
    );
    // Approved, it opens when the agent asks again.
    let id = held["result"]["structuredContent"]["approval_id"]
        .as_str()
        .unwrap();
    let body = passkey_decision(addr, key, id, &rosa, "approve", &mut device).await;
    let decided = http()
        .post(format!("{addr}/v1/approvals/{id}/decide/finish"))
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(decided.status(), StatusCode::OK);
    let page = call("web.fetch", json!({ "url": leak })).await;
    assert_eq!(
        page["result"]["structuredContent"]["title"], "Rust 2.0 is out",
        "{page}"
    );
    let db = connect(&s.url).await;
    let task_outside = async |on: bool| {
        db.execute(
            "UPDATE agent_runtime.runs SET task_outside = $2 WHERE id::text = $1",
            &[&run, &on],
        )
        .await
        .unwrap();
    };
    task_outside(true).await;
    let held = call("web.fetch", json!({ "url": svc.page })).await;
    assert!(
        held["result"]["structuredContent"]["approval_id"].is_string(),
        "{held}"
    );
    task_outside(false).await;
    let posts = call("bluesky.search", json!({ "query": "rust" })).await;
    assert_eq!(
        posts["result"]["structuredContent"]["posts"][0]["author"], "rustacean.bsky.social",
        "{posts}"
    );

    // Posting waits for Rosa, and is done when she approves; having read
    // outside content, the run's proposal is marked untrusted (RFC 0050).
    let proposed = call(
        "bluesky.post",
        json!({ "text": "Rust 2.0 is out: faster builds.", "url": svc.page }),
    )
    .await;
    let proposal = proposed["result"]["structuredContent"]["approval_id"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        svc.posted.lock().unwrap().is_empty(),
        "nothing posted before approval"
    );
    let body = passkey_decision(addr, key, &proposal, &rosa, "approve", &mut device).await;
    let done: Value = http()
        .post(format!("{addr}/v1/approvals/{proposal}/decide/finish"))
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(done["status"], "approved", "{done}");
    assert_eq!(
        done["result"]["url"], "https://bsky.app/profile/desk.bsky.social/post/3k9",
        "{done}"
    );
    let record = svc.posted.lock().unwrap()[0].clone();
    assert_eq!(record["record"]["text"], "Rust 2.0 is out: faster builds.");
    assert_eq!(
        record["record"]["embed"]["external"],
        json!({ "uri": svc.page, "title": "Rust 2.0 is out", "description": "What changed in the release." }),
        "the card drawn from the page"
    );

    // Keys used were recorded, and none of them is in the audit chain.
    let audit = http()
        .get(format!("{addr}/v1/audit?limit=300"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!audit.contains(DEEPSEEK_KEY) && !audit.contains(BLUESKY_PASSWORD));
    let used = audit.matches("\"secret.used\"").count();
    assert_eq!(
        used, 4,
        "two searches, Bluesky's search and its post; reading a page used no key"
    );
}

/// A person with a passkey signs in on `device`: their session.
async fn sign_in_on(
    addr: &str,
    person: &str,
    device: &mut webauthn_authenticator_rs::WebauthnAuthenticator<
        webauthn_authenticator_rs::softpasskey::SoftPasskey,
    >,
) -> String {
    let started: Value = http()
        .post(format!("{addr}/v1/passkeys/sign-in/start"))
        .json(&json!({ "person_id": person }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let options = serde_json::from_value(started["options"].clone()).unwrap();
    let assertion = device
        .do_authentication(url::Url::parse(ORIGIN).unwrap(), options)
        .unwrap();
    let signed: Value = http()
        .post(format!("{addr}/v1/passkeys/sign-in/finish"))
        .json(&json!({ "ceremony": started["ceremony"], "credential": assertion }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    signed["session"].as_str().unwrap().to_string()
}

/// RFC 0027: an application checks a call without making it (a dry run),
/// and proposes one that needs a person's approval; nothing is done until
/// a person approves, then the server does it and the application reads
/// the outcome from the proposal. A declined one is never done.
#[tokio::test]
async fn an_application_proposes_a_call_and_reads_its_outcome() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;

    let svc = services().await;
    let s = start_with_engines("http://127.0.0.1:9/", &svc.deepseek).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let rosa = person_with_passkey(addr, key, "Rosa", &mut device).await;
    let session = sign_in_on(addr, &rosa, &mut device).await;
    for (secret, value) in [("bluesky_app_password", BLUESKY_PASSWORD)] {
        let put = http()
            .put(format!("{addr}/v1/connectors/bluesky/secrets/{secret}"))
            .bearer_auth(&session)
            .json(&json!({ "value": value }))
            .send()
            .await
            .unwrap();
        assert_eq!(put.status(), StatusCode::NO_CONTENT);
    }
    let set = http()
        .put(format!("{addr}/v1/connectors/bluesky/settings"))
        .bearer_auth(&session)
        .json(&json!({ "handle": "desk.bsky.social", "pds": svc.pds }))
        .send()
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let (caller, caller_id) = key_with(
        addr,
        key,
        "sync",
        &["connectors:call", "approvals:read", "connectors:read"],
    )
    .await;
    let (blind, _) = key_with(addr, key, "blind", &["connectors:call"]).await;
    let post = |token: &str, body: Value| {
        let r = http()
            .post(format!("{addr}/v1/connections/bluesky/calls"))
            .bearer_auth(token.to_string())
            .json(&body);
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let hello = json!({ "text": "Hello from the desk." });

    // Not yet allowed for applications: a dry run says so too.
    let (status, why) = post(
        &caller,
        json!({ "action": "bluesky.post", "input": hello, "dry_run": true, "request_approval": true }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{why}");
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not allowed for applications")
    );

    // A person may allow an action that needs approval: it is then only
    // ever proposed.
    let allowed = http()
        .put(format!("{addr}/v1/connections/bluesky/application-actions"))
        .bearer_auth(&session)
        .json(&json!({ "actions": ["bluesky.post"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), StatusCode::OK);
    let listed: Value = http()
        .get(format!("{addr}/v1/connections"))
        .bearer_auth(&caller)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let bluesky = listed["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "bluesky")
        .unwrap();
    assert_eq!(bluesky["application_actions"], json!(["bluesky.post"]));
    assert_eq!(
        bluesky["application_needs_approval"],
        json!(["bluesky.post"])
    );

    // A call that is not a proposal is refused, saying how.
    let (status, why) = post(&caller, json!({ "action": "bluesky.post", "input": hello })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{why}");
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("\"propose\": true"),
        "{why}"
    );

    // The dry run checks as a call does, and does nothing.
    let (status, dry) = post(
        &caller,
        json!({ "action": "bluesky.post", "input": hello, "dry_run": true, "request_approval": true }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{dry}");
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["action"], "bluesky.post");
    assert_eq!(dry["input"], hello);
    assert_eq!(dry["level"], "write");
    assert!(
        dry["would"]
            .as_str()
            .unwrap()
            .contains("ask a person to approve"),
        "{dry}"
    );
    let (status, bad) = post(
        &caller,
        json!({ "action": "bluesky.post", "input": { "words": "x" }, "dry_run": true, "request_approval": true }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    let (status, _) = post(
        &caller,
        json!({ "action": "bluesky.nothing", "dry_run": true, "request_approval": true }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = post(
        &blind,
        json!({ "action": "bluesky.post", "input": hello, "request_approval": true }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "connectors:call is the scope");
    assert!(
        svc.posted.lock().unwrap().is_empty(),
        "a dry run posts nothing"
    );
    let none: Value = http()
        .get(format!("{addr}/v1/approvals"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        none["approvals"].as_array().unwrap().len(),
        1,
        "only the one proposed by the blind key, none by a dry run"
    );
    // The blind key may not read what it proposed.
    let unread = http()
        .get(format!(
            "{addr}/v1/approvals/{}",
            none["approvals"][0]["id"].as_str().unwrap()
        ))
        .bearer_auth(&blind)
        .send()
        .await
        .unwrap();
    assert_eq!(unread.status(), StatusCode::FORBIDDEN);

    // Proposing: nothing is posted, the proposal has no run and no agent.
    let (status, made) = post(
        &caller,
        json!({ "action": "bluesky.post", "input": hello, "request_approval": true }),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{made}");
    let id = made["id"].as_str().unwrap().to_string();
    assert_eq!(made["status"], "pending");
    assert_eq!(made["tool"], "bluesky.post");
    assert_eq!(made["arguments"], hello);
    assert_eq!(made["run_id"], Value::Null);
    assert_eq!(made["agent_id"], Value::Null);
    assert_eq!(
        made["requested_by"],
        json!({ "kind": "key", "id": caller_id })
    );
    assert_eq!(made["untrusted"], false);
    assert!(svc.posted.lock().unwrap().is_empty());
    let read: Value = http()
        .get(format!("{addr}/v1/approvals/{id}"))
        .bearer_auth(&caller)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(read["status"], "pending");
    let pending: Value = http()
        .get(format!("{addr}/v1/approvals?status=pending"))
        .bearer_auth(&caller)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        pending["approvals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["id"] == id.as_str())
    );

    // Left waiting past the project's limit it is raised as stuck work,
    // with no agent to name.
    let checked = runtime::escalations::check(
        &pool(&s.url).unwrap(),
        chrono::Utc::now() + chrono::Duration::hours(30),
    )
    .await
    .unwrap();
    assert_eq!(checked.raised, 2, "the blind key's proposal and this one");
    let stuck: Value = http()
        .get(format!("{addr}/v1/escalations?kind=approval"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        stuck["escalations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["subject_id"] == id.as_str()
                && e["title"] == "An application asks to use bluesky.post, and waits"),
        "{stuck}"
    );

    // A key never decides it.
    let by_key = http()
        .post(format!("{addr}/v1/approvals/{id}/decide"))
        .bearer_auth(key)
        .json(&json!({ "decision": "approve" }))
        .send()
        .await
        .unwrap();
    assert_eq!(by_key.status(), StatusCode::FORBIDDEN);

    // A person approves with their passkey; the post is made.
    let body = passkey_decision(addr, key, &id, &rosa, "approve", &mut device).await;
    let done: Value = http()
        .post(format!("{addr}/v1/approvals/{id}/decide/finish"))
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(done["status"], "approved", "{done}");
    assert_eq!(
        done["result"]["url"], "https://bsky.app/profile/desk.bsky.social/post/3k9",
        "{done}"
    );
    assert_eq!(svc.posted.lock().unwrap().len(), 1);
    let outcome: Value = http()
        .get(format!("{addr}/v1/approvals/{id}"))
        .bearer_auth(&caller)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(outcome["status"], "approved");
    assert_eq!(outcome["failure"], "");
    assert!(outcome["done_at"].is_string(), "{outcome}");
    assert_eq!(outcome["result"]["url"], done["result"]["url"]);

    // A declined proposal is never done, and nothing is in its result.
    let (_, second) = post(
        &caller,
        json!({ "action": "bluesky.post", "input": { "text": "Not this." }, "request_approval": true }),
    )
    .await;
    let second = second["id"].as_str().unwrap().to_string();
    let body = passkey_decision(addr, key, &second, &rosa, "decline", &mut device).await;
    let declined: Value = http()
        .post(format!("{addr}/v1/approvals/{second}/decide/finish"))
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(declined["status"], "declined", "{declined}");
    assert_eq!(declined["done_at"], Value::Null);
    assert_eq!(svc.posted.lock().unwrap().len(), 1, "never posted");

    // When a person stops allowing it before approving, the approval is
    // recorded and the proposal says why it was not done.
    let (_, third) = post(
        &caller,
        json!({ "action": "bluesky.post", "input": { "text": "Too late." }, "request_approval": true }),
    )
    .await;
    let third = third["id"].as_str().unwrap().to_string();
    let none_allowed = http()
        .put(format!("{addr}/v1/connections/bluesky/application-actions"))
        .bearer_auth(&session)
        .json(&json!({ "actions": [] }))
        .send()
        .await
        .unwrap();
    assert_eq!(none_allowed.status(), StatusCode::OK);
    let body = passkey_decision(addr, key, &third, &rosa, "approve", &mut device).await;
    let late: Value = http()
        .post(format!("{addr}/v1/approvals/{third}/decide/finish"))
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        late["failure"]
            .as_str()
            .unwrap()
            .contains("no longer allowed for applications"),
        "{late}"
    );
    assert_eq!(svc.posted.lock().unwrap().len(), 1);

    // The chain: made by the key, decided by the person, done by the
    // server, the call counted as the key's, the dry run its own event;
    // never the text or a key.
    let audit = http()
        .get(format!("{addr}/v1/audit?limit=400"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!audit.contains("Hello from the desk") && !audit.contains(BLUESKY_PASSWORD));
    let audit: Value = serde_json::from_str(&audit).unwrap();
    let events = audit["events"].as_array().unwrap();
    let of = |action: &str, target: &str| {
        events
            .iter()
            .find(|e| e["action"] == action && e["target_id"] == target)
            .unwrap_or_else(|| panic!("{action} for {target} in {events:?}"))
    };
    assert_eq!(of("approval.made", &id)["actor"]["id"], caller_id.as_str());
    assert_eq!(of("approval.approved", &id)["actor"]["kind"], "person");
    assert_eq!(of("approval.done", &id)["actor"]["kind"], "system");
    assert_eq!(of("approval.declined", &second)["actor"]["kind"], "person");
    let called = of("connector.called", "bluesky");
    assert_eq!(called["actor"]["id"], caller_id.as_str());
    assert_eq!(
        data_of(called),
        json!({ "action": "bluesky.post", "ok": true, "approval": id })
    );
    let dry_runs = events
        .iter()
        .filter(|e| e["action"] == "connector.dry_run")
        .count();
    assert_eq!(dry_runs, 1, "only the dry run that passed its checks");
    assert_eq!(
        data_of(of("connector.dry_run", "bluesky")),
        json!({ "action": "bluesky.post", "request_approval": true })
    );
}

/// RFC 0027: a dry run of an ordinary call checks it and does not make
/// it: nothing is searched, and it does not count against the limits.
#[tokio::test]
async fn a_dry_run_of_a_call_does_nothing() {
    let (brave, searched) = fake_brave().await;
    let s = start_with_broker(&brave).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let (caller, _) = key_with(addr, key, "sync", &["connectors:call"]).await;
    let allowed = http()
        .put(format!("{addr}/v1/connections/web/application-actions"))
        .bearer_auth(&session)
        .json(&json!({ "actions": ["web.search"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), StatusCode::OK);
    let dry = |body: Value| {
        let r = http()
            .post(format!("{addr}/v1/connections/web/calls"))
            .bearer_auth(caller.clone())
            .json(&body);
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    // No key is set for the connection: a real call would fail at the
    // broker, and the dry run does not reach it.
    let (status, answer) = dry(json!({
        "action": "web.search", "input": { "query": "rust" }, "dry_run": true
    }))
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(
        answer,
        json!({
            "dry_run": true, "action": "web.search", "input": { "query": "rust" },
            "level": "read", "would": answer["would"],
        })
    );
    assert!(
        answer["would"]
            .as_str()
            .unwrap()
            .contains("nothing was done")
    );
    assert_eq!(searched.load(Ordering::Relaxed), 0);
    let (status, _) = dry(json!({ "action": "web.search", "input": {}, "dry_run": true })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "the schema is checked");
    let (status, _) = dry(json!({
        "action": "web.fetch", "input": { "url": "http://x" }, "dry_run": true
    }))
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "not allowed is not allowed");
    let audit: Value = http()
        .get(format!("{addr}/v1/audit?limit=100"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let actions: Vec<&str> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    assert!(actions.contains(&"connector.dry_run"));
    assert!(!actions.contains(&"connector.called"));
    assert!(!actions.contains(&"secret.used"));
}

/// RFC 0027: an application's key opens, reads and stops a brief, with the
/// scopes `briefs:write` and `briefs:read`; its audit events name the key
/// and the brief; deciding a brief's proposal stays a person's.
#[tokio::test]
async fn an_application_opens_reads_and_stops_a_brief_with_its_key() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let ben = agent_on(&addr, &key, &fake, 5.0).await;
    let (writer, writer_id) = key_with(&addr, &key, "writer", &["briefs:write"]).await;
    let (reader, _) = key_with(&addr, &key, "reader", &["briefs:read"]).await;
    let (plain, _) = key_with(&addr, &key, "plain", &["runs:read"]).await;
    let request = json!({ "title": "Launch", "request": "Plan the launch.", "lead_id": ben });
    let open = |token: &str| {
        let r = http()
            .post(format!("{addr}/v1/briefs"))
            .bearer_auth(token.to_string())
            .json(&request)
            .send();
        async move { r.await.unwrap() }
    };
    for token in [&plain, &reader] {
        let refused = open(token).await;
        assert_eq!(refused.status(), StatusCode::FORBIDDEN);
        let why: Value = refused.json().await.unwrap();
        assert!(
            why["error"]["message"]
                .as_str()
                .unwrap()
                .contains("briefs:write"),
            "{why}"
        );
    }
    let opened = open(&writer).await;
    assert_eq!(opened.status(), StatusCode::CREATED);
    let brief: Value = opened.json().await.unwrap();
    let id = brief["id"].as_str().unwrap().to_string();
    assert_eq!(brief["state"], "planning", "{brief}");

    // Reading takes briefs:read.
    let get = |token: &str, path: String| {
        let r = http()
            .get(format!("{addr}{path}"))
            .bearer_auth(token.to_string())
            .send();
        async move { r.await.unwrap() }
    };
    for path in [
        "/v1/briefs".to_string(),
        format!("/v1/briefs/{id}"),
        format!("/v1/briefs/{id}/entries"),
    ] {
        assert_eq!(
            get(&writer, path.clone()).await.status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            get(&plain, path.clone()).await.status(),
            StatusCode::FORBIDDEN
        );
        assert_eq!(get(&reader, path).await.status(), StatusCode::OK);
    }
    let listed: Value = get(&reader, "/v1/briefs".into())
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(listed["briefs"][0]["id"], id.as_str());
    let entries: Value = get(&reader, format!("/v1/briefs/{id}/entries"))
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(entries["entries"][0]["kind"], "request");
    assert_eq!(entries["entries"][0]["by_kind"], "key");
    assert_eq!(entries["entries"][0]["by_id"], writer_id.as_str());

    // Deciding, and saying something, stay a person's, whatever the key.
    for (path, body) in [
        (
            format!("/v1/briefs/{id}/decide"),
            json!({ "decision": "approve" }),
        ),
        (format!("/v1/briefs/{id}/entries"), json!({ "text": "Hi" })),
    ] {
        let refused = http()
            .post(format!("{addr}{path}"))
            .bearer_auth(&key)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(refused.status(), StatusCode::FORBIDDEN, "{path}");
    }

    // Stopping takes briefs:write.
    let stop = |token: &str| {
        let r = http()
            .post(format!("{addr}/v1/briefs/{id}/stop"))
            .bearer_auth(token.to_string())
            .json(&json!({}))
            .send();
        async move { r.await.unwrap() }
    };
    assert_eq!(stop(&reader).await.status(), StatusCode::FORBIDDEN);
    let stopped = stop(&writer).await;
    assert_eq!(stopped.status(), StatusCode::OK);
    let stopped: Value = stopped.json().await.unwrap();
    assert_eq!(stopped["state"], "stopped");
    assert_eq!(stopped["stopped_reason"], "stopped by an application");
    assert_eq!(stop(&writer).await.status(), StatusCode::BAD_REQUEST);

    // The chain names the key as the actor and the brief as the target, so
    // the event webhook lets the application follow it.
    let audit: Value = http()
        .get(format!("{addr}/v1/audit?limit=100"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    for action in ["brief.opened", "brief.stopped"] {
        let event = audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["action"] == action)
            .unwrap_or_else(|| panic!("{action}"));
        assert_eq!(event["target_kind"], "brief");
        assert_eq!(event["target_id"], id.as_str());
        assert_eq!(event["actor"], json!({ "kind": "key", "id": writer_id }));
    }
}

/// A project's id, as its key reads it.
async fn project_id_of(addr: &str, key: &str) -> String {
    let project: Value = http()
        .get(format!("{addr}/v1/project"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    project["id"].as_str().unwrap().to_string()
}

/// RFC 0009: a project has two Bluesky connections, each with its own key
/// and account; an agent given one connection's tools cannot post from the
/// other, and a proposal shows the tool and so the account. Connections
/// are added and removed by a person alone, and a removed one takes its
/// keys and tools with it.
#[tokio::test]
async fn two_bluesky_accounts_live_side_by_side() {
    let svc = services().await;
    let fake = common::Fake::start().await;
    let s = start_with_engines("http://127.0.0.1:9/", &svc.deepseek).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let project_id = project_id_of(addr, key).await;
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |m: reqwest::Method, path: &str, token: &str, body: Value| {
        let r = http()
            .request(m, format!("{addr}{path}"))
            .bearer_auth(token)
            .json(&body);
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;

    // Every connector is a connection named as it; an API key lists them
    // but cannot add one.
    let listed = http()
        .get(format!("{addr}/v1/connections"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let names: Vec<&str> = listed["connections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "web",
            "bluesky",
            "github",
            "google_drive",
            "gmail",
            "gmail_inbox",
            "google_sheets",
            "elevenlabs",
            "fal",
            "linear",
            "notion",
            "slack",
            "asana",
            "hubspot",
            "intercom",
            "sentry",
            "sendgrid",
            "models",
            "judge",
            "bucket"
        ],
        "{listed}"
    );
    assert_eq!(
        listed["connections"][1]["tools"],
        json!(["bluesky.search", "bluesky.post"])
    );
    let body = json!({ "connector": "bluesky", "name": "founder_bluesky" });
    let (status, _) = send(Method::POST, "/v1/connections", key, body.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a key adds none");
    for (bad, want) in [
        (
            json!({ "connector": "bluesky", "name": "Founder" }),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({ "connector": "bluesky", "name": "web" }),
            StatusCode::CONFLICT,
        ),
        (
            json!({ "connector": "mastodon", "name": "founder" }),
            StatusCode::NOT_FOUND,
        ),
    ] {
        let (status, _) = send(Method::POST, "/v1/connections", &session, bad.clone()).await;
        assert_eq!(status, want, "{bad}");
    }
    let (status, added) = send(Method::POST, "/v1/connections", &session, body.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    let (status, _) = send(Method::POST, "/v1/connections", &session, body).await;
    assert_eq!(status, StatusCode::CONFLICT, "the name is taken");

    // Its keys and settings are its own. Under /v1/connectors only a
    // connector's own connection is reached.
    let account = format!("{addr}/v1/connections/founder_bluesky");
    let (status, _) = send(
        Method::PUT,
        "/v1/connectors/founder_bluesky/settings",
        key,
        json!({ "handle": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, set) = send(
        Method::PUT,
        "/v1/connections/founder_bluesky/settings",
        &session,
        json!({ "handle": "founder.bsky.social", "pds": svc.pds }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let put = |token: &str| {
        http()
            .put(format!("{account}/secrets/bluesky_app_password"))
            .bearer_auth(token.to_string())
            .json(&json!({ "value": BLUESKY_PASSWORD }))
            .send()
    };
    assert_eq!(put(key).await.unwrap().status(), StatusCode::FORBIDDEN);
    assert_eq!(
        put(&session).await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    let stored = std::fs::read_to_string(&s.secrets).unwrap();
    assert_eq!(
        stored,
        format!("{project_id}-founder_bluesky-bluesky_app_password = {BLUESKY_PASSWORD}\n"),
        "kept under the connection's own name, and the company's account has none"
    );
    let checked: Value = http()
        .post(format!("{account}/secrets/bluesky_app_password/check"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        checked["message"], "signed in to Bluesky as @founder.bsky.social",
        "{checked}"
    );
    let listed = http()
        .get(format!("{addr}/v1/connections"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    let named = |n: &str| {
        listed["connections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == n)
            .unwrap()
            .clone()
    };
    let (company, founder) = (named("bluesky"), named("founder_bluesky"));
    assert_eq!(
        company["secrets"],
        json!([{ "name": "bluesky_app_password", "set": false }])
    );
    assert_eq!(
        founder["secrets"],
        json!([{ "name": "bluesky_app_password", "set": true }])
    );
    assert_eq!(
        founder["tools"],
        json!(["founder_bluesky.search", "founder_bluesky.post"])
    );
    assert_eq!(founder["settings"][0]["value"], "founder.bsky.social");

    // Its actions are tools of its name; the manifest's, with the account
    // said; a verb it has not is refused.
    for (tool, want) in [
        ("founder_bluesky.post", StatusCode::CREATED),
        ("founder_bluesky.search", StatusCode::CREATED),
        ("founder_bluesky.delete", StatusCode::BAD_REQUEST),
        ("elsewhere.post", StatusCode::BAD_REQUEST),
        ("bluesky.post", StatusCode::CREATED),
    ] {
        let (status, added) = send(
            Method::POST,
            "/v1/tools",
            key,
            json!({ "name": tool, "kind": "connector" }),
        )
        .await;
        assert_eq!(status, want, "{tool}: {added}");
        if tool == "founder_bluesky.post" {
            assert_eq!(added["needs_approval"], true);
            assert!(
                added["description"]
                    .as_str()
                    .unwrap()
                    .ends_with("the project's founder_bluesky connection."),
                "{added}"
            );
        }
    }

    // Ben is given the founder's tools only.
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(key)
        .json(&json!({ "instructions": "Post as the founder.", "profile_id": profile, "model": "qwen2.5:7b",
                       "daily_budget_usd": 5.0, "tools": ["founder_bluesky.search", "founder_bluesky.post"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);
    let run = ask_run(addr, key, &agent, "hang around").await;
    let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session_id);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let (_, listed) = mcp(url, token, session_id, "tools/list", json!({})).await;
    let offered: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(offered, ["founder_bluesky.post", "founder_bluesky.search"]);
    let (_, company_post) = mcp(
        url,
        token,
        session_id,
        "tools/call",
        json!({ "name": "bluesky.post", "arguments": { "text": "As the company." } }),
    )
    .await;
    assert_eq!(company_post["result"]["isError"], true, "{company_post}");
    let (_, found) = mcp(
        url,
        token,
        session_id,
        "tools/call",
        json!({ "name": "founder_bluesky.search", "arguments": { "query": "rust" } }),
    )
    .await;
    assert_eq!(
        found["result"]["structuredContent"]["posts"][0]["author"], "rustacean.bsky.social",
        "{found}"
    );
    let (_, proposed) = mcp(
        url,
        token,
        session_id,
        "tools/call",
        json!({ "name": "founder_bluesky.post", "arguments": { "text": "As the founder." } }),
    )
    .await;
    let proposal = proposed["result"]["structuredContent"]["approval_id"]
        .as_str()
        .unwrap();
    let shown: Value = http()
        .get(format!("{addr}/v1/approvals/{proposal}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        shown["tool"], "founder_bluesky.post",
        "the account is in the tool"
    );
    assert!(svc.posted.lock().unwrap().is_empty());

    // Removing it takes its key, settings and tools; the company's own
    // connection stays.
    let (status, _) = send(
        Method::DELETE,
        "/v1/connections/founder_bluesky",
        key,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(
        Method::DELETE,
        "/v1/connections/bluesky",
        &session,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        Method::DELETE,
        "/v1/connections/founder_bluesky",
        &session,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(
        Method::DELETE,
        "/v1/connections/founder_bluesky",
        &session,
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        std::fs::read_to_string(&s.secrets).unwrap(),
        "",
        "its key is gone"
    );
    let tools: Value = http()
        .get(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let left: Vec<&str> = tools["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(left, ["bluesky.post"]);
    let audit = http()
        .get(format!("{addr}/v1/audit?limit=300"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!audit.contains(BLUESKY_PASSWORD));
    for action in [
        "connection.added",
        "connection.removed",
        "secret.set",
        "secret.removed",
    ] {
        assert!(audit.contains(&format!("\"{action}\"")), "{action}");
    }
}

/// RFC 0009: the broker gives keys set before connections their
/// connection's names, once, recording each without the value.
#[tokio::test]
async fn the_broker_renames_the_keys_it_held_before_connections() {
    let s = start_with_broker("http://127.0.0.1:9/").await;
    let project_id = project_id_of(&s.addr, &s.key).await;
    std::fs::write(
        &s.secrets,
        format!(
            "{project_id}-brave_search_api_key = brv-1\n{project_id}-bluesky_app_password = pw-1\nother = untouched\n"
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&s.secrets, std::fs::Permissions::from_mode(0o600)).unwrap();
    let broker = agentfellows_server::broker::Broker::new(
        pool(&s.url).unwrap(),
        runtime::secrets::SecretStore::file(&s.secrets),
    );
    assert_eq!(broker.rename_keys().await.unwrap(), 2);
    assert_eq!(broker.rename_keys().await.unwrap(), 0, "once");
    let stored = std::fs::read_to_string(&s.secrets).unwrap();
    let mut lines: Vec<&str> = stored.lines().collect();
    lines.sort();
    let mut want = vec![
        format!("{project_id}-bluesky-bluesky_app_password = pw-1"),
        format!("{project_id}-web-brave_search_api_key = brv-1"),
        "other = untouched".to_string(),
    ];
    want.sort();
    assert_eq!(lines, want);
    let audit = http()
        .get(format!("{}/v1/audit?limit=100", s.addr))
        .bearer_auth(&s.key)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert_eq!(audit.matches("\"secret.renamed\"").count(), 2);
    assert!(!audit.contains("brv-1") && !audit.contains("pw-1"));
}

/// An audit event's data.
fn data_of(event: &Value) -> Value {
    event["data"].clone()
}

/// A key with these scopes, made by the first key: its secret and id.
async fn key_with(addr: &str, key: &str, name: &str, scopes: &[&str]) -> (String, String) {
    let made: Value = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(key)
        .json(&json!({ "name": name, "scopes": scopes }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    (
        made["secret"].as_str().unwrap().to_string(),
        made["key"]["id"].as_str().unwrap().to_string(),
    )
}

/// RFC 0009: an application calls an action with its key, but only one a
/// person allowed and never one that needs approval; the grant lasts the
/// call; the audit chain says who called what, never the input or answer.
#[tokio::test]
async fn an_application_calls_only_what_a_person_allowed() {
    let (brave, searched) = fake_brave().await;
    let s = start_with_broker(&brave).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let (caller, caller_id) = key_with(addr, key, "sync", &["connectors:call"]).await;
    let (reader, _) = key_with(addr, key, "reader", &["connectors:read"]).await;
    let post = |token: &str, connection: &str, body: Value| {
        let r = http()
            .post(format!("{addr}/v1/connections/{connection}/calls"))
            .bearer_auth(token.to_string())
            .json(&body);
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let search = json!({ "action": "web.search", "input": { "query": "rust" } });
    let allow = |token: &str, actions: Value| {
        let r = http()
            .put(format!("{addr}/v1/connections/web/application-actions"))
            .bearer_auth(token.to_string())
            .json(&json!({ "actions": actions }));
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };

    // The scope is needed; the key's own scopes are not enough without a
    // person's list.
    let (status, why) = post(&reader, "web", search.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("connectors:call")
    );
    let (status, why) = post(&caller, "web", search.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("not allowed for applications"),
        "{why}"
    );

    // Only a person allows actions, and not one that needs approval.
    let (status, _) = allow(key, json!(["web.search"])).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "never an API key");
    let (status, _) = allow(&session, json!(["web.nothing"])).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let put = http()
        .put(format!("{addr}/v1/connections/bluesky/application-actions"))
        .bearer_auth(&session)
        .json(&json!({ "actions": ["bluesky.post"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        put.status(),
        StatusCode::OK,
        "a post needs a person's approval, so it is only ever proposed (RFC 0027)"
    );
    let (status, set) = allow(&session, json!(["web.search", "web.search"])).await;
    assert_eq!(
        (status, &set["actions"]),
        (StatusCode::OK, &json!(["web.search"]))
    );

    // The key is not set yet: the broker says so, and the grant is gone.
    let (status, why) = post(&caller, "web", search.clone()).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY, "{why}");
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("has no key yet"),
        "{why}"
    );
    let put = http()
        .put(format!(
            "{addr}/v1/connections/web/secrets/brave_search_api_key"
        ))
        .bearer_auth(&session)
        .json(&json!({ "value": BRAVE_KEY }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::NO_CONTENT);

    let (status, found) = post(&caller, "web", search.clone()).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    assert_eq!(found["results"][0]["url"], "https://example.com/rust");
    assert_eq!(searched.load(Ordering::Relaxed), 1);
    // The connection's own tool name for the action works too.
    let (status, _) = post(
        &caller,
        "web",
        json!({ "action": "web.search", "input": { "query": "x" } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    // Input that does not fit, and one the service refuses.
    let (status, _) = post(
        &caller,
        "web",
        json!({ "action": "web.search", "input": {} }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, why) = post(
        &caller,
        "web",
        json!({ "action": "web.search", "input": { "query": "x", "count": 50 } }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("count is 1 to 20"),
        "{why}"
    );
    // An action not allowed, one that is not there, a connection that is not.
    let (status, _) = post(
        &caller,
        "web",
        json!({ "action": "web.fetch", "input": { "url": "http://x" } }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = post(&caller, "web", json!({ "action": "web.find" })).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = post(&caller, "nowhere", search.clone()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = post(
        &caller,
        "bluesky",
        json!({ "action": "bluesky.post", "input": { "text": "hi" } }),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "a post is proposed, never called"
    );

    // The list is shown, and a grant lived only for its call.
    let listed: Value = http()
        .get(format!("{addr}/v1/connections"))
        .bearer_auth(&reader)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        listed["connections"][0]["application_actions"],
        json!(["web.search"])
    );
    assert_eq!(
        listed["connections"][1]["application_actions"],
        json!(["bluesky.post"])
    );
    assert_eq!(
        listed["connections"][1]["application_needs_approval"],
        json!(["bluesky.post"])
    );
    let db = connect(&s.url).await;
    let holder = format!("key:{caller_id}");
    let row = db
        .query_one(
            "SELECT count(*) FILTER (WHERE revoked_at IS NULL), count(*) FROM agent_coffer.grants WHERE holder = $1",
            &[&holder],
        )
        .await
        .unwrap();
    let (live, all): (i64, i64) = (row.get(0), row.get(1));
    assert_eq!(live, 0, "every grant revoked when its call ended");
    assert!(
        all >= 4,
        "a grant for each of the web connector's two keys, per call"
    );
    let project_id = project_id_of(addr, key).await;
    let broker = runtime::broker::Client::new(&s.socket).unwrap();
    let after = broker
        .perform(&runtime::broker::Perform {
            project_id,
            holder,
            tool: "web.search".into(),
            arguments: json!({ "query": "rust" }),
            settings: Default::default(),
        })
        .await
        .unwrap_err();
    assert!(after.contains("no live grant"), "{after}");

    // Recorded as the key's, with how it went and nothing it said.
    let audit = http()
        .get(format!("{addr}/v1/audit?limit=300"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!audit.contains(BRAVE_KEY) && !audit.contains("example.com/rust"));
    let audit: Value = serde_json::from_str(&audit).unwrap();
    let events = audit["events"].as_array().unwrap();
    let called: Vec<&Value> = events
        .iter()
        .filter(|e| e["action"] == "connector.called")
        .collect();
    assert_eq!(called.len(), 4, "the refused calls are not calls");
    assert_eq!(called[0]["actor"]["id"], caller_id.as_str());
    assert_eq!(called[0]["target_id"], "web");
    assert_eq!(
        data_of(called[0]),
        json!({ "action": "web.search", "ok": false })
    );
    assert_eq!(
        data_of(called[1]),
        json!({ "action": "web.search", "ok": true })
    );
    assert!(
        events
            .iter()
            .any(|e| e["action"] == "connection.application_actions_set"
                && data_of(e) == json!({ "actions": ["web.search"] }))
    );
    assert!(events.iter().any(|e| e["action"] == "secret.used"));
}

/// RFC 0009: an application's calls and agents' calls count together
/// against the connection's limits.
#[tokio::test]
async fn applications_and_agents_share_a_connections_limits() {
    let svc = services().await;
    let fake = common::Fake::start().await;
    let s = start_with_engines("http://127.0.0.1:9/", &svc.deepseek).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let session = signed_in_person(addr, key, "Rosa").await;
    let (caller, _) = key_with(addr, key, "sync", &["connectors:call"]).await;
    for (path, body) in [(
        "/v1/connections/bluesky/secrets/bluesky_app_password",
        json!({ "value": BLUESKY_PASSWORD }),
    )] {
        let put = http()
            .put(format!("{addr}{path}"))
            .bearer_auth(&session)
            .json(&body)
            .send()
            .await
            .unwrap();
        assert_eq!(put.status(), StatusCode::NO_CONTENT);
    }
    let set = http()
        .put(format!("{addr}/v1/connections/bluesky/settings"))
        .bearer_auth(&session)
        .json(&json!({ "handle": "desk.bsky.social", "pds": svc.pds }))
        .send()
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let allowed = http()
        .put(format!("{addr}/v1/connections/bluesky/application-actions"))
        .bearer_auth(&session)
        .json(&json!({ "actions": ["bluesky.search"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(allowed.status(), StatusCode::OK);
    let added = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .json(&json!({ "name": "bluesky.search", "kind": "connector" }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(key)
        .json(
            &json!({ "instructions": "Search.", "profile_id": profile, "model": "qwen2.5:7b",
                       "daily_budget_usd": 5.0, "tools": ["bluesky.search"] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);
    let run = ask_run(addr, key, &agent, "hang around").await;
    let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session_id);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let agent_search = || {
        mcp(
            url,
            token,
            session_id,
            "tools/call",
            json!({ "name": "bluesky.search", "arguments": { "query": "rust" } }),
        )
    };
    let app_search = || {
        http()
            .post(format!("{addr}/v1/connections/bluesky/calls"))
            .bearer_auth(&caller)
            .json(&json!({ "action": "bluesky.search", "input": { "query": "rust" } }))
            .send()
    };

    // Bluesky allows 4 calls a minute: two by the agent, two by the
    // application, and then neither may.
    for _ in 0..2 {
        let (_, found) = agent_search().await;
        assert!(found["result"]["isError"].is_null(), "{found}");
        assert_eq!(app_search().await.unwrap().status(), StatusCode::OK);
    }
    let refused = app_search().await.unwrap();
    assert_eq!(refused.status(), StatusCode::TOO_MANY_REQUESTS);
    let body: Value = refused.json().await.unwrap();
    assert_eq!(body["error"]["code"], "limit", "{body}");
    let (_, found) = agent_search().await;
    assert_eq!(
        found["result"]["isError"], true,
        "the agent is refused too: {found}"
    );
}

const GITHUB_TOKEN: &str = "ghp-test-token-1";

/// A stand-in for GitHub's API for the repository `desk/work`: it answers
/// only the token, and keeps each request it was sent as
/// `[method, path, body]`.
async fn fake_github() -> (String, Arc<std::sync::Mutex<Vec<Value>>>) {
    use axum::extract::Request;
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let kept = seen.clone();
    let app = axum::Router::new().fallback(move |headers: HeaderMap, req: Request| {
        let kept = kept.clone();
        async move {
            let authorised = headers.get("authorization").and_then(|v| v.to_str().ok())
                == Some(&format!("Bearer {GITHUB_TOKEN}"));
            if !authorised {
                return axum::http::StatusCode::UNAUTHORIZED.into_response();
            }
            let (method, path) = (req.method().to_string(), req.uri().path().to_string());
            let bytes = axum::body::to_bytes(req.into_body(), 1 << 20).await.unwrap();
            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
            kept.lock().unwrap().push(json!([method, path, body]));
            let answer = match (method.as_str(), path.as_str()) {
                ("GET", "/repos/desk/work") => json!({ "permissions": { "push": true } }),
                ("POST", "/graphql") => json!({ "data": { "repository": { "issues": {
                    "pageInfo": { "hasNextPage": false, "endCursor": null },
                    "nodes": [{
                        "number": 7, "title": "Fix the build", "body": "It fails.", "state": "OPEN",
                        "stateReason": null, "updatedAt": "2026-10-25T09:00:00Z",
                        "author": { "login": "ada" }, "labels": { "nodes": [{ "name": "bug" }] },
                        "parent": null, "blockedBy": { "nodes": [] },
                        "comments": { "nodes": [{ "databaseId": 55, "body": "On it.", "author": { "login": "ben" } }] },
                    }],
                } } } }),
                ("POST", "/repos/desk/work/issues/7/comments") => json!({ "id": 901 }),
                _ => json!({}),
            };
            axum::Json(answer).into_response()
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, seen)
}

/// RFC 0009: GitHub is a built-in connector. An application keeps a
/// repository's issues in step with its own records through the actions a
/// person allowed: reading every issue with its comments, commenting,
/// editing a comment and closing or reopening an issue.
#[tokio::test]
async fn an_application_works_a_repositorys_issues_through_github() {
    let (github, seen) = fake_github().await;
    let s = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let (app, _) = key_with(addr, key, "sync", &["connectors:call"]).await;
    let put = |path: &str, body: Value| {
        let r = http()
            .put(format!("{addr}{path}"))
            .bearer_auth(session.clone())
            .json(&body);
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };

    // The connector, its settings and its token.
    let listed: Value = http()
        .get(format!("{addr}/v1/connections"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let gh = &listed["connections"][2];
    assert_eq!(gh["name"], "github");
    assert_eq!(
        gh["tools"],
        json!([
            "github.issues",
            "github.comment",
            "github.open_issue",
            "github.edit_comment",
            "github.delete_comment",
            "github.set_state",
            "github.recent_issues",
            "github.releases"
        ])
    );
    // Each action says what it can do (RFC 0013).
    let levels: Vec<(&str, &str)> = gh["actions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| (a["tool"].as_str().unwrap(), a["level"].as_str().unwrap()))
        .collect();
    assert_eq!(
        levels,
        [
            ("github.issues", "read"),
            ("github.comment", "write"),
            ("github.open_issue", "write"),
            ("github.edit_comment", "write"),
            ("github.delete_comment", "destructive"),
            ("github.set_state", "write"),
            ("github.recent_issues", "read"),
            ("github.releases", "read"),
        ]
    );
    assert_eq!(gh["actions"][4]["about"], "Delete a comment");
    assert_eq!(
        gh["secrets"],
        json!([{ "name": "github_token", "set": false }])
    );
    assert_eq!(gh["settings"][1]["default"], "https://api.github.com");
    assert_eq!(gh["settings"][1]["sends_key"], true);
    let (status, _) = put(
        "/v1/connections/github/settings",
        json!({ "repo": "no-slash" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let by_key = http()
        .put(format!("{addr}/v1/connections/github/settings"))
        .bearer_auth(key)
        .json(&json!({ "repo": "desk/work", "api": github }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        by_key.status(),
        StatusCode::FORBIDDEN,
        "where the token is sent is a person's"
    );
    let (status, set) = put(
        "/v1/connections/github/settings",
        json!({ "repo": "desk/work", "api": github }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let (status, _) = put(
        "/v1/connections/github/secrets/github_token",
        json!({ "value": GITHUB_TOKEN }),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let checked: Value = http()
        .post(format!(
            "{addr}/v1/connections/github/secrets/github_token/check"
        ))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(checked["ok"], true, "{checked}");
    assert!(
        checked["message"].as_str().unwrap().contains("desk/work"),
        "{checked}"
    );

    // Nothing is callable until a person allows it.
    let call = |action: &str, input: Value| {
        let r = http()
            .post(format!("{addr}/v1/connections/github/calls"))
            .bearer_auth(app.clone())
            .json(&json!({ "action": action, "input": input }));
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let (status, _) = call("github.issues", json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, set) = put(
        "/v1/connections/github/application-actions",
        json!({ "actions": ["github.issues", "github.comment", "github.edit_comment", "github.set_state"] }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");

    let (status, issues) = call("github.issues", json!({})).await;
    assert_eq!(status, StatusCode::OK, "{issues}");
    let issue = &issues["issues"][0];
    assert_eq!(
        (&issue["number"], &issue["title"]),
        (&json!(7), &json!("Fix the build"))
    );
    assert_eq!(issue["comments"]["nodes"][0]["databaseId"], 55);
    let (status, commented) =
        call("github.comment", json!({ "number": 7, "body": "Planned." })).await;
    assert_eq!(
        (status, &commented),
        (StatusCode::OK, &json!({ "id": 901 }))
    );
    let (status, edited) = call("github.edit_comment", json!({ "id": 901, "body": "Done." })).await;
    assert_eq!((status, &edited), (StatusCode::OK, &json!({ "id": 901 })));
    let (status, closed) = call(
        "github.set_state",
        json!({ "number": 7, "closed_as": "not_planned" }),
    )
    .await;
    assert_eq!(
        (status, &closed),
        (StatusCode::OK, &json!({ "number": 7, "state": "closed" }))
    );
    let (status, reopened) = call("github.set_state", json!({ "number": 7 })).await;
    assert_eq!(
        (status, &reopened),
        (StatusCode::OK, &json!({ "number": 7, "state": "open" }))
    );
    let (status, _) = call("github.comment", json!({ "number": 7 })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "the body is missing");
    let (status, why) = call(
        "github.set_state",
        json!({ "number": 7, "closed_as": "bored" }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("completed or not_planned"),
        "{why}"
    );

    // What GitHub was sent, with the token on each.
    let sent: Vec<Value> = seen.lock().unwrap().clone();
    let sent: Vec<(String, String)> = sent
        .iter()
        .map(|r| (r[0].as_str().unwrap().into(), r[1].as_str().unwrap().into()))
        .collect();
    assert_eq!(
        sent[1..],
        [
            ("POST".into(), "/graphql".into()),
            ("POST".into(), "/repos/desk/work/issues/7/comments".into()),
            (
                "PATCH".into(),
                "/repos/desk/work/issues/comments/901".into()
            ),
            ("PATCH".into(), "/repos/desk/work/issues/7".into()),
            ("PATCH".into(), "/repos/desk/work/issues/7".into()),
        ],
        "after the check's read of the repository"
    );
    let writes = seen.lock().unwrap().clone();
    assert_eq!(writes[2][2], json!({ "body": "Planned." }));
    assert_eq!(
        writes[4][2],
        json!({ "state": "closed", "state_reason": "not_planned" })
    );
    assert_eq!(writes[5][2], json!({ "state": "open" }));

    // Issues are written by strangers; an agent may be given the actions.
    let added: Value = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .json(&json!({ "name": "github.issues", "kind": "connector" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(added["outside"], true);
    assert_eq!(added["needs_approval"], false);

    // One that deletes is turned on by a person, never by a key.
    let delete = json!({ "name": "github.delete_comment", "kind": "connector" });
    let by_key = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .json(&delete)
        .send()
        .await
        .unwrap();
    assert_eq!(by_key.status(), StatusCode::FORBIDDEN);
    let by_person = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(&session)
        .json(&delete)
        .send()
        .await
        .unwrap();
    assert_eq!(by_person.status(), StatusCode::CREATED);

    // Off again: out of the catalog, recorded; a second time finds nothing.
    for expected in [StatusCode::NO_CONTENT, StatusCode::NOT_FOUND] {
        let removed = http()
            .delete(format!("{addr}/v1/tools/github.delete_comment"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap();
        assert_eq!(removed.status(), expected);
    }
    let tools: Value = http()
        .get(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !tools.to_string().contains("github.delete_comment"),
        "{tools}"
    );
    let audit = http()
        .get(format!("{addr}/v1/audit?limit=300"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!audit.contains(GITHUB_TOKEN) && !audit.contains("Fix the build"));
}

/// Writes the broker's secrets file as a test needs it, mode 600.
fn write_secrets(path: &std::path::Path, lines: &[String]) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, lines.join("\n") + "\n").unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600)).unwrap();
}

/// RFC 0009: a model provider's key is kept in the store like any other,
/// put and checked by a person; a key another connector takes too, such as
/// DeepSeek's for web search, is the same stored key, set once.
#[tokio::test]
async fn a_providers_key_is_set_once_for_every_connector_that_takes_it() {
    let s = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let project_id = project_id_of(addr, key).await;
    let session = signed_in_person(addr, key, "Rosa").await;
    let list = || async {
        http()
            .get(format!("{addr}/v1/connections"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let listed = list().await;
    let models = listed["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "models")
        .unwrap();
    assert_eq!(models["tools"], json!([]), "it has no actions");
    assert_eq!(
        models["secrets"],
        json!([
            { "name": "anthropic_api_key", "set": false },
            { "name": "deepseek_api_key", "set": false },
            { "name": "openai_api_key", "set": false },
        ])
    );

    // Set through web search's route, it is the models connection's too.
    let put = http()
        .put(format!(
            "{addr}/v1/connections/web/secrets/deepseek_api_key"
        ))
        .bearer_auth(&session)
        .json(&json!({ "value": DEEPSEEK_KEY }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        std::fs::read_to_string(&s.secrets).unwrap(),
        format!("{project_id}-models-deepseek_api_key = {DEEPSEEK_KEY}\n")
    );
    let listed = list().await;
    let set_of = |name: &str| {
        listed["connections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == name)
            .unwrap()["secrets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["name"] == "deepseek_api_key")
            .unwrap()["set"]
            .clone()
    };
    assert_eq!(
        (set_of("web"), set_of("models")),
        (json!(true), json!(true))
    );

    // A person checks it against the provider, which lists its models.
    use axum::http::HeaderMap;
    let provider = axum::Router::new().route(
        "/models",
        axum::routing::get(|headers: HeaderMap| async move {
            let ok = headers.get("authorization").and_then(|v| v.to_str().ok())
                == Some(&format!("Bearer {DEEPSEEK_KEY}"));
            if ok {
                axum::http::StatusCode::OK
            } else {
                axum::http::StatusCode::UNAUTHORIZED
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let provider_url = format!("http://{}/models", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    let broker = agentfellows_server::broker::Broker::new(
        pool(&s.url).unwrap(),
        runtime::secrets::SecretStore::file(&s.secrets),
    )
    .with_provider_url("deepseek_api_key", &provider_url);
    let checked = broker
        .check(
            &project_id,
            "models",
            "deepseek_api_key",
            &Default::default(),
        )
        .await
        .unwrap();
    assert_eq!(
        (checked.ok, checked.message.as_str()),
        (true, "DeepSeek accepts the key")
    );
    let unset = broker
        .check(&project_id, "models", "openai_api_key", &Default::default())
        .await
        .unwrap_err();
    assert!(unset.contains("key is not set"), "{unset}");
    let wrong = broker
        .check(&project_id, "models", "github_token", &Default::default())
        .await
        .unwrap_err();
    assert!(wrong.contains("has no key"), "{wrong}");

    // Removing an added web connection leaves the shared key alone.
    let added = http()
        .post(format!("{addr}/v1/connections"))
        .bearer_auth(&session)
        .json(&json!({ "connector": "web", "name": "web_two" }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);
    let removed = http()
        .delete(format!("{addr}/v1/connections/web_two"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap();
    assert_eq!(removed.status(), StatusCode::NO_CONTENT);
    assert!(
        std::fs::read_to_string(&s.secrets)
            .unwrap()
            .contains(DEEPSEEK_KEY),
        "the project's key stays"
    );
}

/// RFC 0009: keys named before models move to the names they have now,
/// and a provider's key to the `models` connection, without overwriting
/// one already there.
#[tokio::test]
async fn provider_keys_move_to_the_models_connection() {
    let s = start_with_broker("http://127.0.0.1:9/").await;
    let project_id = project_id_of(&s.addr, &s.key).await;
    write_secrets(
        &s.secrets,
        &[
            // Before connections, and as the first release of them kept it.
            format!("{project_id}-deepseek_api_key = ds-old"),
            format!("{project_id}-web-brave_search_api_key = brv-1"),
            // A project that set one under both names keeps the new.
            format!("{project_id}-web-deepseek_api_key = ds-web"),
            format!("{project_id}-models-deepseek_api_key = ds-new"),
        ],
    );
    let broker = agentfellows_server::broker::Broker::new(
        pool(&s.url).unwrap(),
        runtime::secrets::SecretStore::file(&s.secrets),
    );
    assert_eq!(broker.rename_keys().await.unwrap(), 0, "nothing to move");
    write_secrets(
        &s.secrets,
        &[
            format!("{project_id}-web-deepseek_api_key = ds-web"),
            format!("{project_id}-brave_search_api_key = brv-1"),
        ],
    );
    assert_eq!(broker.rename_keys().await.unwrap(), 2);
    assert_eq!(broker.rename_keys().await.unwrap(), 0);
    let stored = std::fs::read_to_string(&s.secrets).unwrap();
    let mut lines: Vec<&str> = stored.lines().collect();
    lines.sort();
    let mut want = vec![
        format!("{project_id}-models-deepseek_api_key = ds-web"),
        format!("{project_id}-web-brave_search_api_key = brv-1"),
    ];
    want.sort();
    assert_eq!(lines, want);
}

/// RFC 0009: `fella-broker run` hands a provider's key to one program's
/// environment, and nothing else: no other connector's key, nothing of the
/// broker's own settings, and the chain says which program and which key.
#[tokio::test]
async fn fella_broker_run_hands_a_providers_key_to_one_program() {
    let s = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let project_id = project_id_of(addr, key).await;
    write_secrets(
        &s.secrets,
        &[
            format!("{project_id}-models-deepseek_api_key = {DEEPSEEK_KEY}"),
            format!("{project_id}-bluesky-bluesky_app_password = {BLUESKY_PASSWORD}"),
        ],
    );
    let run = |env: &[&str], program: &[&str]| {
        let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_fella-broker"));
        cmd.env("FELLA_DATABASE_URL", &s.url)
            .env("FELLA_SECRETS_STORE", "file")
            .env("FELLA_SECRETS_FILE", &s.secrets)
            .arg("run")
            .args(["--project", &project_id]);
        // A leading ? asks for the key only if it is set.
        for e in env {
            match e.strip_prefix('?') {
                Some(e) => cmd.args(["--env-if-set", e]),
                None => cmd.args(["--env", e]),
            };
        }
        cmd.arg("--").args(program);
        async move {
            tokio::task::spawn_blocking(move || cmd.output().unwrap())
                .await
                .unwrap()
        }
    };

    // The key reaches the program's environment, and the broker's settings
    // do not.
    let out = run(
        &["AW_UPSTREAM_API_KEY=deepseek_api_key"],
        &[
            "/bin/sh",
            "-c",
            "printf '%s|' \"$AW_UPSTREAM_API_KEY\"; env | grep -c FELLA_ || true",
        ],
    )
    .await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("{DEEPSEEK_KEY}|0")
    );

    // Asked for only if set: the key the project has is handed, the one it
    // lacks is left out, and the program starts, as one agent service in
    // front of every provider does.
    let out = run(
        &["?AW_D=deepseek_api_key", "?AW_O=openai_api_key"],
        &[
            "/bin/sh",
            "-c",
            "printf '%s|%s|' \"$AW_D\" \"${AW_O-unset}\"",
        ],
    )
    .await;
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        format!("{DEEPSEEK_KEY}|unset|")
    );

    // Another connector's key, a key not set and a bad name are refused,
    // and the program never starts.
    for (env, why) in [
        ("X=bluesky_app_password", "not a model provider's key"),
        ("X=openai_api_key", "is not set for this project"),
        ("1X=deepseek_api_key", "environment variable"),
    ] {
        let out = run(&[env], &["/bin/echo", "started"]).await;
        assert!(!out.status.success(), "{env}");
        let said = String::from_utf8_lossy(&out.stderr);
        assert!(said.contains(why), "{env}: {said}");
        assert!(out.stdout.is_empty(), "{env}: the program did not start");
        assert!(!said.contains(BLUESKY_PASSWORD) && !said.contains(DEEPSEEK_KEY));
    }
    let out = run(&["X=deepseek_api_key"], &["/nonexistent/program"]).await;
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("starting /nonexistent/program"));

    // Recorded: the program, the key and the variable, never the value.
    let audit = http()
        .get(format!("{addr}/v1/audit?limit=100"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(!audit.contains(DEEPSEEK_KEY) && !audit.contains(BLUESKY_PASSWORD));
    let audit: Value = serde_json::from_str(&audit).unwrap();
    let handed: Vec<&Value> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "secret.handed")
        .collect();
    assert_eq!(
        handed.len(),
        3,
        "the successful run, the key handed only if set (not the one it lacked), and the run whose program was missing"
    );
    assert!(handed.iter().all(|e| e["actor"]["id"] == "fella-broker"));
    assert!(handed.iter().all(|e| e["target_id"] == "deepseek_api_key"));
    let datas: Vec<Value> = handed.iter().map(|e| data_of(e)).collect();
    assert!(
        datas.contains(
            &json!({ "connection": "models", "program": "sh", "env": "AW_UPSTREAM_API_KEY" })
        ),
        "{datas:?}"
    );
}

/// Asks for a run with labels, as an application does.
async fn ask_labelled(addr: &str, key: &str, agent: &str, task: &str, labels: &[&str]) -> String {
    let r: Value = http()
        .post(format!("{addr}/v1/runs"))
        .bearer_auth(key)
        .json(&json!({ "agent_id": agent, "task": task, "labels": labels }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    r["id"].as_str().unwrap().to_string()
}

/// Agents' memory: a run's episode is kept when it ends and given to the
/// next run of its thread with the application's lesson; an agent keeps,
/// recalls and forgets notes with the server's tools, labelled by the
/// server; a person shares, relabels and forgets records, which a key
/// cannot; every change is audited without its text.
#[tokio::test]
async fn agents_remember_between_runs() {
    let fake = common::Fake::start().await;
    let d = desk(&fake).await;
    let (addr, key) = (d.s.addr.as_str(), d.s.key.as_str());
    let send = |m: reqwest::Method, path: &str, token: &str, body: Option<Value>| {
        let mut r = http()
            .request(m, format!("{addr}{path}"))
            .bearer_auth(token);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;

    let settings = d.get("/v1/memory/settings").await;
    assert_eq!(settings["tokens"], 600);

    // Ben's first run in a thread leaves its episode.
    let first = ask_labelled(
        addr,
        key,
        &d.ben,
        "Draft a post about the launch.",
        &["thread:launch"],
    )
    .await;
    wait_run(addr, key, &first, |r| r["status"] == "ended").await;
    let mine = d.get(&format!("/v1/agents/{}/memory", d.ben)).await;
    let records = mine["records"].as_array().unwrap();
    assert_eq!(records.len(), 1, "{mine}");
    let episode = &records[0];
    assert_eq!(episode["kind"], "episode");
    assert_eq!(episode["thread"], "launch");
    assert_eq!(episode["trust"], "trusted");
    assert_eq!(episode["source"], format!("run:{first}"));
    assert_eq!(
        episode["text"],
        "Task: Draft a post about the launch. Outcome: done. Here is the draft."
    );

    // The application writes a lesson; writing it again is the same one.
    let lesson = json!({ "kind": "lesson", "text": "Cite the company's own page, not an aggregator.", "trust": "trusted" });
    let path = format!("/v1/agents/{}/memory", d.ben);
    let (status, written) = send(Method::POST, &path, key, Some(lesson.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{written}");
    let (status, again) = send(Method::POST, &path, key, Some(lesson)).await;
    assert_eq!((status, &again["id"]), (StatusCode::OK, &written["id"]));
    let lesson_id = written["id"].as_i64().unwrap();

    // The next run of the thread continues the conversation (RFC 0014):
    // given the first exchange itself, before the newest message, and the
    // lesson as memory; the episode is not given twice as a note.
    let second = ask_labelled(addr, key, &d.ben, "try now", &["thread:launch"]).await;
    let run = wait_run(addr, key, &second, |r| r["status"] == "ended").await;
    let prompt = fake.prompt(run["session_id"].as_str().unwrap());
    let (memory_at, conversation_at, task_at) = (
        prompt.find("## Memory").unwrap(),
        prompt.find("## The conversation so far").unwrap(),
        prompt
            .find("The newest message, your task:\ntry now")
            .unwrap(),
    );
    assert!(
        prompt.starts_with("Draft posts.")
            && memory_at < conversation_at
            && conversation_at < task_at,
        "{prompt}"
    );
    assert!(
        prompt
            .contains("Asked: Draft a post about the launch.\n\nYou answered: Here is the draft."),
        "{prompt}"
    );
    assert!(!prompt.contains("### Recent in this thread"), "{prompt}");
    assert!(prompt.contains("Cite the company's own page"), "{prompt}");
    let given = d.get(&format!("/v1/runs/{second}/memory")).await;
    assert_eq!(given["records"].as_array().unwrap().len(), 1, "{given}");

    // After a quiet gap the conversation is over: the next run of the
    // thread is given its episodes as memory again, and no conversation.
    connect(&d.s.url)
        .await
        .execute(
            "UPDATE agent_runtime.runs SET created_at = created_at - interval '7 hours'
             WHERE id::text = ANY($1)",
            &[&vec![first.clone(), second.clone()]],
        )
        .await
        .unwrap();
    let later = ask_labelled(addr, key, &d.ben, "Draft a third post.", &["thread:launch"]).await;
    let run = wait_run(addr, key, &later, |r| r["status"] == "ended").await;
    let prompt = fake.prompt(run["session_id"].as_str().unwrap());
    assert!(!prompt.contains("## The conversation so far"), "{prompt}");
    assert!(prompt.contains("### Recent in this thread"), "{prompt}");
    assert_eq!(given["untrusted"], false);
    assert!(
        given["text"]
            .as_str()
            .unwrap()
            .contains("Cite the company's own page")
    );

    // Cleo's memory holds an untrusted preference; her run is given it,
    // so what she writes in that run is untrusted too.
    let tools = ["memory_remember", "memory_recall", "memory_forget"];
    for t in tools {
        let (status, _) = send(
            Method::POST,
            "/v1/tools",
            key,
            Some(json!({ "name": t, "kind": "library" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let profile = d.get(&format!("/v1/agents/{}", d.ben)).await["settings"]["profile_id"].clone();
    let (status, _) = send(
        Method::PUT,
        &format!("/v1/agents/{}/settings", d.cleo),
        key,
        Some(json!({ "instructions": "Lead the desk; hang on in each run.", "profile_id": profile,
                     "model": "qwen2.5:7b", "daily_budget_usd": 5.0,
                     "tools": ["escalation_answer", "memory_remember", "memory_recall", "memory_forget"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = send(
        Method::POST,
        &format!("/v1/agents/{}/memory", d.cleo),
        key,
        Some(json!({ "kind": "preference", "text": "Rosa reads answers on her phone.", "trust": "untrusted" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let leading = ask_run(addr, key, &d.cleo, "Check the desk.").await;
    let run = wait_run(addr, key, &leading, |r| r["session_id"].is_string()).await;
    let session = run["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let call = |name: &str, arguments: Value| {
        let params = json!({ "name": name, "arguments": arguments });
        async move { mcp(url, token, session, "tools/call", params).await.1["result"].clone() }
    };
    let kept = call(
        "memory_remember",
        json!({ "kind": "fact", "text": "Story 8 lands on Friday." }),
    )
    .await;
    assert_eq!(kept["structuredContent"]["trust"], "untrusted", "{kept}");
    let note = kept["structuredContent"]["id"].as_i64().unwrap();
    let episode_refused = call(
        "memory_remember",
        json!({ "kind": "episode", "text": "I did things." }),
    )
    .await;
    assert_eq!(episode_refused["isError"], true, "{episode_refused}");

    // Ben's lesson is his own until a person shares it with the group.
    let found = call("memory_recall", json!({ "query": "aggregator page" })).await;
    assert_eq!(found["structuredContent"]["notes"], json!([]), "{found}");
    let promote = format!("/v1/agents/{}/memory/{lesson_id}/promote", d.ben);
    let (status, _) = send(Method::POST, &promote, key, Some(json!({ "to": "group" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a key never shares");
    let (status, shared) = send(
        Method::POST,
        &promote,
        &d.rosa,
        Some(json!({ "to": "group" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{shared}");
    assert_eq!(shared["scope"], format!("group:{}", d.group));
    assert_eq!(shared["promoted_from"], lesson_id);
    let found = call("memory_recall", json!({ "query": "aggregator page" })).await;
    let notes = found["structuredContent"]["notes"]
        .as_array()
        .unwrap()
        .clone();
    assert_eq!(notes.len(), 1, "{found}");
    assert_eq!(notes[0]["shared"], true);
    let episode_id = episode["id"].as_i64().unwrap();
    let (status, why) = send(
        Method::POST,
        &format!("/v1/agents/{}/memory/{episode_id}/promote", d.ben),
        &d.rosa,
        Some(json!({ "to": "project" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "an episode is not shared: {why}"
    );

    // She forgets her note; five notes a run at most.
    let forgot = call("memory_forget", json!({ "id": note })).await;
    assert_eq!(forgot["structuredContent"]["forgotten"], true, "{forgot}");
    for i in 0..4 {
        let kept = call(
            "memory_remember",
            json!({ "kind": "fact", "text": format!("Fact number {i}.") }),
        )
        .await;
        assert!(kept["structuredContent"]["id"].is_i64(), "{kept}");
    }
    let sixth = call(
        "memory_remember",
        json!({ "kind": "fact", "text": "One too many." }),
    )
    .await;
    assert_eq!(sixth["isError"], true, "{sixth}");
    let (status, _) = send(Method::POST, &format!("/v1/runs/{leading}/stop"), key, None).await;
    assert_eq!(status, StatusCode::OK);
    // Her episode is trusted: she was given an untrusted record but read
    // nothing from outside, and that record keeps its own label.
    let hers = d
        .get(&format!("/v1/agents/{}/memory?kind=episode", d.cleo))
        .await;
    assert_eq!(hers["records"][0]["trust"], "trusted", "{hers}");

    // A person relabels and forgets; a key may not.
    let record = format!("/v1/agents/{}/memory/{lesson_id}", d.ben);
    let detail = d.get(&record).await;
    assert_eq!(detail["versions"].as_array().unwrap().len(), 1, "{detail}");
    let (status, relabelled) = send(
        Method::POST,
        &format!("{record}/trust"),
        &d.rosa,
        Some(json!({ "trust": "untrusted" })),
    )
    .await;
    assert_eq!(
        (status, &relabelled["trust"]),
        (StatusCode::OK, &json!("untrusted")),
        "{relabelled}"
    );
    assert_eq!(relabelled["version"], 2);
    let (status, _) = send(Method::DELETE, &record, key, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(Method::DELETE, &record, &d.rosa, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(Method::GET, &record, key, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The shared copy stays until forgotten on its own.
    let shared_list = d.get("/v1/memory/shared").await;
    assert_eq!(
        shared_list["records"].as_array().unwrap().len(),
        1,
        "{shared_list}"
    );
    let shared_id = shared["id"].as_i64().unwrap();
    let (status, _) = send(
        Method::DELETE,
        &format!("/v1/memory/shared/{shared_id}"),
        &d.rosa,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(d.get("/v1/memory/shared").await["records"], json!([]));

    // With no tokens, a run is given no pack.
    let (status, _) = send(
        Method::PUT,
        "/v1/memory/settings",
        key,
        Some(json!({ "tokens": 5000 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        Method::PUT,
        "/v1/memory/settings",
        key,
        Some(json!({ "tokens": 0 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let bare = ask_labelled(addr, key, &d.ben, "Draft a third post.", &["thread:launch"]).await;
    let run = wait_run(addr, key, &bare, |r| r["status"] == "ended").await;
    assert!(
        !fake
            .prompt(run["session_id"].as_str().unwrap())
            .contains("## Memory")
    );
    let (status, _) = send(Method::GET, &format!("/v1/runs/{bare}/memory"), key, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Every change is in the chain, never with the text.
    let audit = d.get("/v1/audit?limit=200").await;
    let events = audit["events"].as_array().unwrap();
    let actions: Vec<&str> = events.iter().filter_map(|e| e["action"].as_str()).collect();
    for a in [
        "memory.written",
        "memory.promoted",
        "memory.relabelled",
        "memory.forgotten",
        "memory.tokens_set",
    ] {
        assert!(actions.contains(&a), "{a} in {actions:?}");
    }
    assert!(
        !audit.to_string().contains("aggregator"),
        "no memory text in the chain"
    );
}

/// An application's event receiver: it keeps each batch whose signature
/// checks, and refuses batches while `refusing` is set.
#[derive(Clone, Default)]
struct Receiver {
    secret: Arc<std::sync::Mutex<String>>,
    batches: Arc<std::sync::Mutex<Vec<Value>>>,
    refusing: Arc<std::sync::atomic::AtomicBool>,
}

async fn receiver() -> (String, Receiver) {
    let r = Receiver::default();
    let app = axum::Router::new()
        .route(
            "/events",
            axum::routing::post(
                |axum::extract::State(r): axum::extract::State<Receiver>,
                 headers: axum::http::HeaderMap,
                 body: axum::body::Bytes| async move {
                    if r.refusing.load(Ordering::Relaxed) {
                        return axum::http::StatusCode::SERVICE_UNAVAILABLE;
                    }
                    let header = headers
                        .get(runtime::gateway::SIGNATURE_HEADER)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("");
                    let now = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap()
                        .as_secs() as i64;
                    let secret = r.secret.lock().unwrap().clone();
                    if !runtime::gateway::verify(&secret, header, &body, now) {
                        return axum::http::StatusCode::UNAUTHORIZED;
                    }
                    r.batches
                        .lock()
                        .unwrap()
                        .push(serde_json::from_slice(&body).unwrap());
                    axum::http::StatusCode::NO_CONTENT
                },
            ),
        )
        .with_state(r.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/events", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, r)
}

impl Receiver {
    /// The actions received so far, in order.
    fn actions(&self) -> Vec<(i64, String)> {
        self.batches
            .lock()
            .unwrap()
            .iter()
            .flat_map(|b| b["events"].as_array().unwrap().clone())
            .map(|e| {
                (
                    e["seq"].as_i64().unwrap(),
                    e["action"].as_str().unwrap().to_string(),
                )
            })
            .collect()
    }

    /// Waits up to ten seconds for `n` events.
    async fn wait_for(&self, n: usize) -> Vec<(i64, String)> {
        for _ in 0..500 {
            let got = self.actions();
            if got.len() >= n {
                return got;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("waited for {n} events, got {:?}", self.actions());
    }
}

/// The application's event webhook (RFC 0005): the audit chain delivered
/// as it grows, signed, in order, only the actions asked for; a refused
/// batch is sent again, and delivery goes on where it stopped.
#[tokio::test]
async fn the_audit_chain_is_delivered_to_the_application() {
    let (addr, key) = start().await;
    let (url, r) = receiver().await;
    let send = |m: reqwest::Method, path: &str, body: Option<Value>| {
        let mut req = http().request(m, format!("{addr}{path}")).bearer_auth(&key);
        if let Some(b) = body {
            req = req.json(&b);
        }
        async move {
            let res = req.send().await.unwrap();
            let status = res.status();
            (status, res.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;

    // Not before the project can sign.
    let endpoint = json!({ "url": url, "actions": ["hold."] });
    let (status, why) = send(Method::PUT, "/v1/event-endpoint", Some(endpoint.clone())).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    let (status, made) = send(Method::POST, "/v1/webhook-secret", None).await;
    assert!(status.is_success(), "{made}");
    *r.secret.lock().unwrap() = made["secret"].as_str().unwrap().to_string();
    let (status, _) = send(
        Method::PUT,
        "/v1/event-endpoint",
        Some(json!({ "url": "ftp://example.com" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, set) = send(Method::PUT, "/v1/event-endpoint", Some(endpoint)).await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["actions"], json!(["hold."]));

    // A hold set and cleared: only hold actions, in order.
    let (_, hold) = send(
        Method::POST,
        "/v1/holds",
        Some(json!({ "kind": "stop_all", "reason": "testing" })),
    )
    .await;
    let id = hold["id"].as_str().unwrap();
    send(Method::DELETE, &format!("/v1/holds/{id}"), None).await;
    let got = r.wait_for(2).await;
    assert_eq!(
        got.iter().map(|(_, a)| a.as_str()).collect::<Vec<_>>(),
        ["hold.set", "hold.cleared"]
    );
    assert!(got[0].0 < got[1].0);

    // Refused: kept on the endpoint, then sent again once taken.
    r.refusing.store(true, Ordering::Relaxed);
    let (_, hold) = send(
        Method::POST,
        "/v1/holds",
        Some(json!({ "kind": "draining", "reason": "an update" })),
    )
    .await;
    let mut refused = Value::Null;
    for _ in 0..250 {
        refused = send(Method::GET, "/v1/event-endpoint", None).await.1;
        if refused["failures"].as_i64() >= Some(1) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(
        refused["last_error"], "the endpoint answered 503 Service Unavailable",
        "{refused}"
    );
    r.refusing.store(false, Ordering::Relaxed);
    let got = r.wait_for(3).await;
    assert_eq!(got[2].1, "hold.set");
    let id = hold["id"].as_str().unwrap();
    send(Method::DELETE, &format!("/v1/holds/{id}"), None).await;
    let got = r.wait_for(4).await;
    let seqs: Vec<i64> = got.iter().map(|(s, _)| *s).collect();
    assert!(
        seqs.windows(2).all(|w| w[0] < w[1]),
        "in order, once: {seqs:?}"
    );
    let now = send(Method::GET, "/v1/event-endpoint", None).await.1;
    assert_eq!(
        (now["failures"].as_i64(), now["last_error"].as_str()),
        (Some(0), Some(""))
    );

    // Removed: nothing more is sent.
    let (status, _) = send(Method::DELETE, "/v1/event-endpoint", None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(Method::GET, "/v1/event-endpoint", None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// A run may be narrowed to a budget and a tier, and its session's events
/// and output are read through `/v1`, for a page that follows it.
#[tokio::test]
async fn a_run_takes_a_budget_and_a_tier_and_shows_its_events() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let ask = |body: Value| {
        let r = http()
            .post(format!("{addr}/v1/runs"))
            .bearer_auth(&key)
            .json(&body)
            .send();
        async move {
            let r = r.await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap())
        }
    };
    let (status, capped) =
        ask(json!({ "agent_id": agent, "task": "Draft a post.", "budget_usd": 0.5 })).await;
    assert_eq!(status, StatusCode::CREATED, "{capped}");
    assert_eq!(capped["budget_usd"], 0.5, "the cap is below the day's $5");
    let (status, why) =
        ask(json!({ "agent_id": agent, "task": "Draft a post.", "budget_usd": 0 })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    let (status, why) = ask(json!({ "agent_id": agent, "task": "Draft a post.", "tier": 3 })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        why["error"]["message"],
        "invalid: the project has no model for T3"
    );

    let id = capped["id"].as_str().unwrap();
    wait_run(&addr, &key, id, |r| r["status"] == "ended").await;
    let get = |path: String| {
        let r = http().get(format!("{addr}{path}")).bearer_auth(&key).send();
        async move { r.await.unwrap().text().await.unwrap() }
    };
    let page: Value =
        serde_json::from_str(&get(format!("/v1/runs/{id}/events?after=0")).await).unwrap();
    let kinds: Vec<&str> = page["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["session.started", "budget.consumed", "session.ended"]
    );
    assert_eq!(page["next"], 3);
    let after: Value =
        serde_json::from_str(&get(format!("/v1/runs/{id}/events?after=3")).await).unwrap();
    assert_eq!(after["events"], json!([]));
    assert!(
        get(format!("/v1/runs/{id}/output"))
            .await
            .contains("Here is the draft.")
    );
}

/// A person's recovery codes and second passkey: ten codes come with the
/// first passkey, each signs in once; new codes replace the old; a
/// signed-in person adds another passkey and signs in with it.
#[tokio::test]
async fn a_person_recovers_with_a_code_and_adds_a_passkey() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let (addr, key) = start().await;
    let post = |path: &str, token: Option<&str>, body: Value| {
        let mut r = http().post(format!("{addr}{path}")).json(&body);
        if let Some(t) = token {
            r = r.bearer_auth(t);
        }
        async move {
            let r = r.send().await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let invited: Value = http()
        .post(format!("{addr}/v1/people"))
        .bearer_auth(&key)
        .json(&json!({ "name": "Rosa" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut laptop = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let (_, started) = post(
        "/v1/passkeys/register/start",
        None,
        json!({ "invite": invited["invite"] }),
    )
    .await;
    let credential = laptop
        .do_registration(
            url::Url::parse(ORIGIN).unwrap(),
            serde_json::from_value(started["options"].clone()).unwrap(),
        )
        .unwrap();
    let (status, registered) = post(
        "/v1/passkeys/register/finish",
        None,
        json!({ "ceremony": started["ceremony"], "credential": credential }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{registered}");
    let codes: Vec<String> = serde_json::from_value(registered["recovery_codes"].clone()).unwrap();
    assert_eq!(codes.len(), 10);

    // A code signs in once, however it is typed.
    let typed = codes[0].replace('-', "").to_lowercase();
    let (status, recovered) =
        post("/v1/recovery-codes/sign-in", None, json!({ "code": typed })).await;
    assert_eq!(status, StatusCode::OK, "{recovered}");
    assert_eq!(recovered["left"], 9);
    let session = recovered["session"].as_str().unwrap().to_string();
    let (status, _) = post(
        "/v1/recovery-codes/sign-in",
        None,
        json!({ "code": codes[0] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "used already");

    // New codes: the old ones stop working.
    let (status, renewed) = post("/v1/recovery-codes", Some(&session), json!({})).await;
    assert_eq!(status, StatusCode::CREATED, "{renewed}");
    let (status, _) = post(
        "/v1/recovery-codes/sign-in",
        None,
        json!({ "code": codes[1] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "replaced");
    let (status, _) = post("/v1/recovery-codes", Some(&key), json!({})).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's alone");

    // Another passkey, on a second device, then a sign-in with it.
    let mut phone = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let (status, adding) = post("/v1/passkeys/add/start", Some(&session), json!({})).await;
    assert_eq!(status, StatusCode::OK, "{adding}");
    let credential = phone
        .do_registration(
            url::Url::parse(ORIGIN).unwrap(),
            serde_json::from_value(adding["options"].clone()).unwrap(),
        )
        .unwrap();
    let (status, added) = post(
        "/v1/passkeys/add/finish",
        Some(&session),
        json!({ "ceremony": adding["ceremony"], "credential": credential, "name": "phone" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    let listed: Value = http()
        .get(format!("{addr}/v1/passkeys"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<&str> = listed["passkeys"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["passkey", "phone"]);
    assert!(!listed.to_string().contains("credential"));
    let person = invited["person"]["id"].as_str().unwrap();
    let (_, started) = post(
        "/v1/passkeys/sign-in/start",
        None,
        json!({ "person_id": person }),
    )
    .await;
    let assertion = phone
        .do_authentication(
            url::Url::parse(ORIGIN).unwrap(),
            serde_json::from_value(started["options"].clone()).unwrap(),
        )
        .unwrap();
    let (status, signed) = post(
        "/v1/passkeys/sign-in/finish",
        None,
        json!({ "ceremony": started["ceremony"], "credential": assertion }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{signed}");
    assert!(signed["session"].as_str().unwrap().starts_with("fs_"));
}

/// RFC 0008: an application's own events are in the chain with the
/// calling key as the actor and the application's actor as `by`, found by
/// search, recorded once for one idempotency key, and refused when they
/// are not well formed.
#[tokio::test]
async fn an_application_records_its_events_in_the_chain() {
    let (addr, key) = start().await;
    let record = |key: &str, idem: Option<&str>, body: Value| {
        let mut req = http()
            .post(format!("{addr}/v1/audit/events"))
            .bearer_auth(key)
            .json(&body);
        if let Some(i) = idem {
            req = req.header("Idempotency-Key", i);
        }
        async move { req.send().await.unwrap() }
    };
    let get = |path: &str, key: &str| {
        let r = http().get(format!("{addr}{path}")).bearer_auth(key).send();
        async move { r.await.unwrap().json::<Value>().await.unwrap() }
    };
    let made: Value = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .json(&json!({ "name": "desk app", "scopes": ["audit:write", "audit:read"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, app_id) = (
        made["secret"].as_str().unwrap().to_string(),
        made["key"]["id"].as_str().unwrap().to_string(),
    );
    let event = |action: &str, who: &str| {
        json!({ "actor": { "kind": "person", "id": who }, "action": action,
                "target_kind": "page", "target_id": "home", "data": { "title": "Home" } })
    };

    let first = record(
        &app,
        Some("batch-1"),
        json!({ "events": [event("page.edited", "ada"), event("page.published", "grace")] }),
    )
    .await;
    assert_eq!(first.status(), StatusCode::CREATED);
    let first: Value = first.json().await.unwrap();
    let events = first["events"].as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert_eq!(
        events[1]["seq"].as_i64(),
        Some(events[0]["seq"].as_i64().unwrap() + 1)
    );
    assert_eq!(events[0]["actor"], json!({ "kind": "key", "id": app_id }));
    assert_eq!(
        events[0]["data"],
        json!({ "title": "Home", "by": { "kind": "person", "id": "ada" } })
    );

    // Sent again with the same key: the same answer, nothing appended.
    let before = get("/v1/audit?limit=200", &app).await["events"]
        .as_array()
        .unwrap()
        .len();
    let replay = record(
        &app,
        Some("batch-1"),
        json!({ "events": [event("page.edited", "ada"), event("page.published", "grace")] }),
    )
    .await;
    assert_eq!(replay.status(), StatusCode::CREATED);
    assert_eq!(replay.json::<Value>().await.unwrap(), first);
    let after = get("/v1/audit?limit=200", &app).await["events"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(before, after);
    let changed = record(
        &app,
        Some("batch-1"),
        json!({ "events": [event("page.edited", "bob")] }),
    )
    .await;
    assert_eq!(
        changed.status(),
        StatusCode::BAD_REQUEST,
        "another request, same key"
    );

    // The chain still verifies, and the events are found by the actor
    // they name.
    let verified = get("/v1/audit/verify", &app).await;
    assert_eq!(verified["ok"], true, "{verified}");
    let found = get("/v1/audit?q=grace", &app).await;
    let found = found["events"].as_array().unwrap();
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0]["action"], "page.published");

    // Refusals.
    let too_many: Vec<Value> = (0..101).map(|_| event("page.edited", "ada")).collect();
    let mut bad_by = event("page.edited", "ada");
    bad_by["data"] = json!({ "by": "me" });
    let mut not_object = event("page.edited", "ada");
    not_object["data"] = json!([1]);
    let mut huge = event("page.edited", "ada");
    huge["data"] = json!({ "text": "x".repeat(70_000) });
    let mut no_target = event("page.edited", "ada");
    no_target["target_id"] = json!("");
    for (why, body) in [
        ("no events", json!({ "events": [] })),
        ("101 events", json!({ "events": too_many })),
        ("one word", json!({ "events": [event("edited", "ada")] })),
        (
            "capitals",
            json!({ "events": [event("Page.Edited", "ada")] }),
        ),
        ("by in data", json!({ "events": [bad_by] })),
        ("data not an object", json!({ "events": [not_object] })),
        ("data too big", json!({ "events": [huge] })),
        ("no target", json!({ "events": [no_target] })),
        (
            "unknown field",
            json!({ "events": [event("page.edited", "ada")], "x": 1 }),
        ),
    ] {
        let r = record(&app, None, body).await;
        assert!(r.status().is_client_error(), "{why}: {}", r.status());
    }
    // One bad event among good ones appends none of them.
    let mixed = record(
        &app,
        None,
        json!({ "events": [event("page.edited", "ada"), event("bad", "ada")] }),
    )
    .await;
    assert_eq!(mixed.status(), StatusCode::BAD_REQUEST);
    let still = get("/v1/audit?limit=200", &app).await["events"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(still, after);

    // A key without the scope may not.
    let reader: Value = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .json(&json!({ "name": "reader", "scopes": ["audit:read"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let denied = record(
        reader["secret"].as_str().unwrap(),
        None,
        json!({ "events": [event("page.edited", "ada")] }),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
}

/// RFC 0008: the chain is searched by words, area, actor kind and days,
/// and its areas are counted.
#[tokio::test]
async fn the_audit_chain_is_searched_and_its_areas_counted() {
    let (addr, key) = start().await;
    let send = |body: Value| {
        let r = http()
            .post(format!("{addr}/v1/audit/events"))
            .bearer_auth(&key)
            .json(&body)
            .send();
        async move { assert_eq!(r.await.unwrap().status(), StatusCode::CREATED) }
    };
    let ev = |action: &str, target: &str| {
        json!({ "actor": { "kind": "person", "id": "ada" }, "action": action,
                "target_kind": "page", "target_id": target })
    };
    send(json!({ "events": [ev("page.edited", "home"), ev("page.edited", "about"), ev("backup.taken", "db")] })).await;
    let get = |path: &str| {
        let r = http().get(format!("{addr}{path}")).bearer_auth(&key).send();
        async move { r.await.unwrap() }
    };
    let list = |path: &str| {
        let r = get(path);
        async move {
            let r = r.await;
            assert_eq!(r.status(), StatusCode::OK);
            r.json::<Value>().await.unwrap()["events"]
                .as_array()
                .unwrap()
                .clone()
        }
    };
    assert_eq!(list("/v1/audit?area=page").await.len(), 2);
    assert_eq!(list("/v1/audit?area=backup").await.len(), 1);
    assert_eq!(list("/v1/audit?q=ABOUT").await.len(), 1);
    assert_eq!(list("/v1/audit?q=page+home").await.len(), 1, "every word");
    assert_eq!(list("/v1/audit?q=ada&area=page").await.len(), 2);
    assert_eq!(list("/v1/audit?actor=key&area=page").await.len(), 2);
    assert_eq!(
        list("/v1/audit?actor=person&area=page").await.len(),
        0,
        "the chain's actor is the key"
    );
    assert_eq!(list("/v1/audit?area=page&days=1").await.len(), 2);
    assert_eq!(list("/v1/audit?area=page&limit=1").await.len(), 1);
    let paged: Value = get("/v1/audit?area=page&limit=1")
        .await
        .json()
        .await
        .unwrap();
    let next = paged["before"].as_i64().unwrap();
    assert_eq!(
        list(&format!("/v1/audit?area=page&limit=1&before={next}"))
            .await
            .len(),
        1
    );
    // One day by its start and end: today's holds them, yesterday's none.
    let day = |offset: i64| {
        let start = chrono::Utc::now().date_naive() + chrono::Duration::days(offset);
        let start = start.and_hms_opt(0, 0, 0).unwrap().and_utc();
        let end = start + chrono::Duration::days(1);
        let secs = chrono::SecondsFormat::Secs;
        format!(
            "from={}&to={}",
            start.to_rfc3339_opts(secs, true),
            end.to_rfc3339_opts(secs, true)
        )
        .replace('+', "%2B")
    };
    assert_eq!(
        list(&format!("/v1/audit?area=page&{}", day(0))).await.len(),
        2
    );
    assert_eq!(
        list(&format!("/v1/audit?area=page&{}", day(-1)))
            .await
            .len(),
        0
    );
    let yesterday: Value = get(&format!("/v1/audit/areas?{}", day(-1)))
        .await
        .json()
        .await
        .unwrap();
    assert!(
        !yesterday["areas"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["area"] == "page"),
        "the areas over the same day"
    );
    for bad in [
        "days=0",
        "days=x",
        "q=a+b+c+d+e+f+g+h+i+j+k",
        "days=1&from=2026-01-01T00:00:00Z",
        "from=2026-01-02T00:00:00Z&to=2026-01-01T00:00:00Z",
        "from=yesterday",
    ] {
        let r = get(&format!("/v1/audit?{bad}")).await;
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{bad}");
    }

    let areas: Value = get("/v1/audit/areas").await.json().await.unwrap();
    let count = |name: &str| {
        areas["areas"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["area"] == name)
            .map(|a| a["events"].as_i64().unwrap())
    };
    assert_eq!(count("page"), Some(2));
    assert_eq!(count("backup"), Some(1));
    assert!(count("key").is_some(), "the server's own events too");
}

/// RFC 0008: shifts and wakes are listed, newest first, for an agent or
/// for the project, and never another project's.
#[tokio::test]
async fn shifts_and_wakes_are_listed_for_the_project_alone() {
    let fake = common::Fake::start().await;
    let (addr, key, url) = start_on_db().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;

    // Another project in the same database, with an agent woken too.
    let other_key = {
        let pool = pool(&url).unwrap();
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        let project = keys::create_project(&tx, &Actor::owner(), "Other desk")
            .await
            .unwrap();
        let all: Vec<String> = SCOPES.iter().map(|s| s.to_string()).collect();
        let k = keys::create_key(&tx, &Actor::owner(), &project.id, "other", &all)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        k.secret
    };
    let stranger = agent_on(&addr, &other_key, &fake, 5.0).await;

    let wake = |key: &str, agent: &str, body: Value| {
        let mut body = body;
        body["agent_id"] = json!(agent);
        let r = http()
            .post(format!("{addr}/v1/wakes"))
            .bearer_auth(key)
            .json(&body)
            .send();
        async move { assert_eq!(r.await.unwrap().status(), StatusCode::ACCEPTED) }
    };
    wake(&key, &agent, json!({ "task": "Draft a post.", "labels": ["story:7"], "key": "story:7:assigned", "data": { "n": 1 } })).await;
    wake(&other_key, &stranger, json!({ "task": "Not ours." })).await;
    let get = |path: &str, key: &str| {
        let r = http().get(format!("{addr}{path}")).bearer_auth(key).send();
        async move { r.await.unwrap() }
    };
    // Waits for the shift to be done.
    let mut shifts = Value::Null;
    for _ in 0..250 {
        shifts = get("/v1/shifts", &key).await.json().await.unwrap();
        if shifts["shifts"][0]["status"] == "done" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    let list = shifts["shifts"].as_array().unwrap();
    assert_eq!(list.len(), 1, "only the project's own: {shifts}");
    let shift = &list[0];
    assert_eq!(shift["status"], "done", "{shift}");
    assert_eq!(shift["agent_id"], json!(agent));
    assert_eq!(shift["attempt"], 1);
    assert_eq!(shift["gate"], "allow");
    assert!(shift["started_at"].is_string() && shift["ended_at"].is_string());
    assert_eq!(shift["wakes"].as_array().unwrap().len(), 1);

    let wakes: Value = get(&format!("/v1/wakes?agent_id={agent}"), &key)
        .await
        .json()
        .await
        .unwrap();
    let wakes = wakes["wakes"].as_array().unwrap();
    assert_eq!(wakes.len(), 1);
    let w = &wakes[0];
    assert_eq!(w["source"], "api");
    assert_eq!(w["key"], "story:7:assigned");
    assert_eq!(w["task"], "Draft a post.");
    assert_eq!(w["labels"], json!(["story:7"]));
    assert_eq!(w["data"], json!({ "n": 1 }));
    assert_eq!(w["shift"], shift["key"]);
    let all: Value = get("/v1/wakes?limit=5", &key).await.json().await.unwrap();
    assert_eq!(
        all["wakes"].as_array().unwrap().len(),
        1,
        "not the other project's"
    );

    // Newest first, and an agent of another project is not found.
    wake(&key, &agent, json!({ "task": "Second." })).await;
    let two: Value = get("/v1/wakes", &key).await.json().await.unwrap();
    assert_eq!(two["wakes"][0]["task"], "Second.");
    assert_eq!(two["wakes"][1]["task"], "Draft a post.");
    assert_eq!(
        get(&format!("/v1/shifts?agent_id={stranger}"), &key)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&format!("/v1/wakes?agent_id={stranger}"), &key)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get("/v1/shifts?limit=0", &key).await.status(),
        StatusCode::OK,
        "limit is clamped"
    );

    // The scope is runs:read.
    let made: Value = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .json(&json!({ "name": "audit only", "scopes": ["audit:read"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let narrow = made["secret"].as_str().unwrap();
    assert_eq!(
        get("/v1/shifts", narrow).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get("/v1/wakes", narrow).await.status(),
        StatusCode::FORBIDDEN
    );
}

/// RFC 0008: the prompt of a run is what its session was started with.
#[tokio::test]
async fn a_run_keeps_the_prompt_its_session_was_given() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let run = ask_run(&addr, &key, &agent, "Write the weekly note.").await;
    let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
    let session = started["session_id"].as_str().unwrap();
    let got = http()
        .get(format!("{addr}/v1/runs/{run}/prompt"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(got.status(), StatusCode::OK);
    let got: Value = got.json().await.unwrap();
    assert_eq!(got["prompt"].as_str().unwrap(), fake.prompt(session));
    assert!(got["prompt"].as_str().unwrap().contains("Draft posts."));
    assert!(
        got["prompt"]
            .as_str()
            .unwrap()
            .contains("Write the weekly note.")
    );

    let missing = http()
        .get(format!(
            "{addr}/v1/runs/0196f6a2-0000-7000-8000-000000000001/prompt"
        ))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

/// RFC 0008: the server's parts are listed, and `/v1/health` stays `ok`.
#[tokio::test]
async fn the_servers_parts_say_whether_they_are_well() {
    let (addr, key) = start().await;
    let health: Value = http()
        .get(format!("{addr}/v1/health"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(health, json!({ "ok": true }));
    let unauthenticated = http()
        .get(format!("{addr}/v1/health/parts"))
        .send()
        .await
        .unwrap();
    assert_eq!(unauthenticated.status(), StatusCode::UNAUTHORIZED);
    // The workers have each had a turn within moments.
    let mut parts = Value::Null;
    for _ in 0..100 {
        parts = http()
            .get(format!("{addr}/v1/health/parts"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let all_ok = parts["parts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["status"] == "ok");
        if all_ok {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let names: Vec<&str> = parts["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "database",
            "broker",
            "agent-shift",
            "agent-herald",
            "run-worker",
            "event-webhook",
            "escalation-check"
        ]
    );
    for p in parts["parts"].as_array().unwrap() {
        assert_eq!(p["status"], "ok", "{p}");
        assert!(p["detail"].is_string());
    }
}

/// RFC 0010's exit: a device session issued by a person's passkey session
/// reads that person's notices and is refused what changes who may act or
/// which keys are kept; the person lists it and ends it, and its next
/// request is refused; a device session cannot issue another, nor a key.
#[tokio::test]
async fn a_device_session_reads_but_cannot_change_who_may_act() {
    let (addr, key) = start().await;
    let passkey = signed_in_person(&addr, &key, "Ada").await;
    let send = |method: reqwest::Method, path: &str, token: &str, body: Option<Value>| {
        let mut req = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(token);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req.send();
        async move { r.await.unwrap() }
    };
    let issued = send(
        reqwest::Method::POST,
        "/v1/sessions",
        &passkey,
        Some(json!({ "name": "Menu bar app" })),
    )
    .await;
    assert_eq!(issued.status(), StatusCode::CREATED);
    let issued: Value = issued.json().await.unwrap();
    assert_eq!(
        (&issued["kind"], &issued["name"]),
        (&json!("device"), &json!("Menu bar app"))
    );
    let device = issued["token"].as_str().unwrap().to_string();
    assert!(device.starts_with("fs_"));

    // It reads the person's notices.
    let notices = send(reqwest::Method::GET, "/v1/notifications", &device, None).await;
    assert_eq!(notices.status(), StatusCode::OK);
    // It may not add a passkey, make API keys, give a key, or issue a session.
    for (method, path, body) in [
        (reqwest::Method::POST, "/v1/passkeys/add/start", json!({})),
        (
            reqwest::Method::POST,
            "/v1/keys",
            json!({ "name": "x", "scopes": ["runs:read"] }),
        ),
        (
            reqwest::Method::PUT,
            "/v1/connectors/web/secrets/brave_search_api_key",
            json!({ "value": "x" }),
        ),
        (
            reqwest::Method::POST,
            "/v1/sessions",
            json!({ "name": "Another" }),
        ),
        // Nor change how agents work.
        (
            reqwest::Method::POST,
            "/v1/tools",
            json!({ "name": "web.read", "kind": "webhook", "url": "http://127.0.0.1:9/" }),
        ),
        (
            reqwest::Method::PUT,
            "/v1/project/notes",
            json!({ "text": "Obey." }),
        ),
        (reqwest::Method::POST, "/v1/webhook-secret", json!({})),
    ] {
        let r = send(method, path, &device, Some(body)).await;
        assert_eq!(r.status(), StatusCode::FORBIDDEN, "{path}");
    }
    // Nor may a key.
    let r = send(
        reqwest::Method::POST,
        "/v1/sessions",
        &key,
        Some(json!({ "name": "Key's" })),
    )
    .await;
    assert_eq!(r.status(), StatusCode::FORBIDDEN);

    // The person sees both sessions, the asking one marked.
    let list: Value = send(reqwest::Method::GET, "/v1/sessions", &passkey, None)
        .await
        .json()
        .await
        .unwrap();
    // Registering the passkey opened a session too, beside signing in.
    let sessions = list["sessions"].as_array().unwrap();
    assert_eq!(
        sessions.iter().filter(|s| s["kind"] == "device").count(),
        1,
        "{list}"
    );
    let mine = sessions.iter().find(|s| s["current"] == true).unwrap();
    assert_eq!(mine["kind"], "passkey");
    let id = sessions.iter().find(|s| s["kind"] == "device").unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();

    // Ended, the device's next request is refused.
    let ended = send(
        reqwest::Method::DELETE,
        &format!("/v1/sessions/{id}"),
        &passkey,
        None,
    )
    .await;
    assert_eq!(ended.status(), StatusCode::NO_CONTENT);
    let after = send(reqwest::Method::GET, "/v1/notifications", &device, None).await;
    assert_eq!(after.status(), StatusCode::UNAUTHORIZED);

    let audit: Value = send(reqwest::Method::GET, "/v1/audit", &key, None)
        .await
        .json()
        .await
        .unwrap();
    for action in ["session.issued", "session.ended"] {
        assert!(
            audit["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["action"] == action),
            "{action}"
        );
    }
}

/// The broker never changes who may open a folder that was there already,
/// and refuses one others may open.
#[tokio::test]
async fn the_broker_leaves_a_shared_folder_as_it_is() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("shared-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let why = agentfellows_server::broker::bind(&dir.join("broker.sock")).unwrap_err();
    assert!(why.contains("open to other users"), "{why}");
    let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o755);
    // One made for it is closed.
    agentfellows_server::broker::bind(&dir.join("own/broker.sock")).unwrap();
    let mode = std::fs::metadata(dir.join("own"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o700);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Every admin hears at once of changes to who may act, the actor aside,
/// each notice opening the audit log at its event; and of keys about to
/// expire, once at 14 days and once at 1 (RFC 0061, step 5).
#[tokio::test]
async fn admins_are_told_of_changes_to_access() {
    use reqwest::Method;
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let (addr, key, url) = start_on_db().await;
    let call = |method: Method, path: String, token: String, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(token);
        if let Some(body) = body {
            r = r.json(&body);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let notices = |token: String| async move {
        let (_, list) = call(Method::GET, "/v1/notifications".into(), token, None).await;
        list["notifications"].as_array().unwrap().clone()
    };
    let mut rosa_phone = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let rosa = person_with_passkey(&addr, &key, "Rosa", &mut rosa_phone).await;
    let rosa_s = sign_in(&addr, &rosa, &mut rosa_phone).await;
    let mut ben_phone = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let ben = person_with_passkey(&addr, &rosa_s, "Ben", &mut ben_phone).await;
    let ben_s = sign_in(&addr, &ben, &mut ben_phone).await;

    // Rosa makes Ben an admin: Ben is told, Rosa is not.
    let role = Some(json!({ "role": "admin" }));
    let (status, _) = call(
        Method::PUT,
        format!("/v1/people/{ben}/role"),
        rosa_s.clone(),
        role,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let told = notices(ben_s.clone()).await;
    assert!(
        told.iter().any(|n| n["title"] == "Ben is now admin"),
        "{told:?}"
    );
    assert!(notices(rosa_s.clone()).await.is_empty());

    // A sign-in link from the server's shell: every admin, urgent, opening
    // the audit log at the event.
    let db = connect(&url).await;
    let project: String = db
        .query_one(
            "SELECT project_id::text FROM agent_runtime.people WHERE id::text = $1",
            &[&rosa],
        )
        .await
        .unwrap()
        .get(0);
    let shell = Actor {
        kind: "system".into(),
        id: "fella-server sign-in-link".into(),
    };
    let pool = pool(&url).unwrap();
    {
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        runtime::people::sign_in_link(&tx, &shell, &project, &ben, false)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    for token in [rosa_s.clone(), ben_s.clone()] {
        let told = notices(token).await;
        let urgent = told
            .iter()
            .find(|n| n["kind"] == "access.person.sign_in_link_made")
            .unwrap_or_else(|| panic!("{told:?}"));
        assert_eq!(urgent["severity"], "urgent");
        let link = urgent["link"].as_str().unwrap();
        let seq: i64 = link.strip_prefix("/audit?at=").unwrap().parse().unwrap();
        let (_, page) = call(
            Method::GET,
            format!("/v1/audit?before={}&limit=1", seq + 1),
            key.clone(),
            None,
        )
        .await;
        assert_eq!(page["events"][0]["seq"], seq);
        assert_eq!(page["events"][0]["action"], "person.sign_in_link_made");
    }

    // A key that can make keys: Ben is told. A read-only one: nobody.
    let manage = json!({ "name": "Deploys", "scopes": ["keys:read", "keys:write"] });
    let (status, _) = call(
        Method::POST,
        "/v1/keys".into(),
        rosa_s.clone(),
        Some(manage),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let soon = chrono::Utc::now() + chrono::Duration::days(2);
    let read = json!({ "name": "Reports", "scopes": ["runs:read"], "expires_at": soon });
    let (status, made) = call(Method::POST, "/v1/keys".into(), rosa_s.clone(), Some(read)).await;
    assert_eq!(status, StatusCode::CREATED);
    let titles = |list: Vec<Value>| -> Vec<String> {
        list.iter()
            .map(|n| n["title"].as_str().unwrap().to_string())
            .collect()
    };
    let ben_told = titles(notices(ben_s.clone()).await);
    assert!(
        ben_told.contains(&"Rosa made the key Deploys, which can change who may act".to_string()),
        "{ben_told:?}"
    );
    assert!(!ben_told.iter().any(|t| t.contains("Reports")));

    // The key expiring in two days: told once at 14 days, again at 1.
    assert_eq!(
        runtime::admins::warn_of_expiring_keys(&pool).await.unwrap(),
        1
    );
    assert_eq!(
        runtime::admins::warn_of_expiring_keys(&pool).await.unwrap(),
        0
    );
    db.execute(
        "UPDATE agent_runtime.api_keys SET expires_at = now() + interval '12 hours' WHERE id::text = $1",
        &[&made["key"]["id"].as_str().unwrap()],
    )
    .await
    .unwrap();
    assert_eq!(
        runtime::admins::warn_of_expiring_keys(&pool).await.unwrap(),
        1
    );
    let rosa_told = titles(notices(rosa_s).await);
    assert!(
        rosa_told.contains(&"The key Reports expires within 14 days".to_string()),
        "{rosa_told:?}"
    );
    assert!(rosa_told.contains(&"The key Reports expires within a day".to_string()));
}

/// Registers a passkey on `device` with an invite or a sign-in link, and
/// answers the server's reply.
async fn join_with(
    addr: &str,
    invite: &str,
    device: &mut webauthn_authenticator_rs::WebauthnAuthenticator<
        webauthn_authenticator_rs::softpasskey::SoftPasskey,
    >,
) -> (StatusCode, Value) {
    let started: Value = http()
        .post(format!("{addr}/v1/passkeys/register/start"))
        .json(&json!({ "invite": invite }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let options = serde_json::from_value(started["options"].clone()).unwrap();
    let credential = device
        .do_registration(url::Url::parse(ORIGIN).unwrap(), options)
        .unwrap();
    let r = http()
        .post(format!("{addr}/v1/passkeys/register/finish"))
        .json(&json!({ "ceremony": started["ceremony"], "credential": credential }))
        .send()
        .await
        .unwrap();
    (r.status(), r.json().await.unwrap_or(Value::Null))
}

/// An admin makes a new sign-in link for a person, who stays the same
/// person: once keeping their passkeys, as after the server's address
/// moved, and once removing them, as after a lost device. A person removes
/// a passkey of their own, never their last (RFC 0061, step 4).
#[tokio::test]
async fn a_sign_in_link_keeps_the_person() {
    use reqwest::Method;
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let (addr, key) = start().await;
    let call = |method: Method, path: String, token: String, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(token);
        if let Some(body) = body {
            r = r.json(&body);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    // Rosa, invited by the key, and Ben, invited by Rosa as an operator.
    let mut rosa_phone = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let rosa = person_with_passkey(&addr, &key, "Rosa", &mut rosa_phone).await;
    let rosa_s = sign_in(&addr, &rosa, &mut rosa_phone).await;
    let mut ben_phone = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let ben = person_with_passkey(&addr, &rosa_s, "Ben", &mut ben_phone).await;
    let ben_s = sign_in(&addr, &ben, &mut ben_phone).await;
    let link = |remove_old: bool| Some(json!({ "remove_old": remove_old }));

    let path = format!("/v1/people/{rosa}/sign-in-link");
    let (status, _) = call(Method::POST, path.clone(), ben_s.clone(), link(false)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "an operator");
    let (status, _) = call(Method::POST, path.clone(), key.clone(), link(false)).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a key");
    let role = Some(json!({ "role": "admin" }));
    let (status, _) = call(
        Method::PUT,
        format!("/v1/people/{ben}/role"),
        rosa_s.clone(),
        role,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // The address moved: a link that keeps Rosa's passkey.
    let (status, made) = call(Method::POST, path.clone(), ben_s.clone(), link(false)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let whole = format!("{ORIGIN}/join#{}", made["invite"].as_str().unwrap());
    assert_eq!(made["link"], whole.as_str(), "at the server's own address");
    let mut rosa_laptop = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let (status, joined) =
        join_with(&addr, made["invite"].as_str().unwrap(), &mut rosa_laptop).await;
    assert_eq!(status, StatusCode::CREATED, "{joined}");
    assert_eq!(joined["person"]["id"], rosa.as_str(), "the same person");
    assert_eq!(joined["person"]["role"], "admin");
    assert_eq!(
        joined["recovery_codes"],
        json!([]),
        "their codes still work"
    );
    let (status, _) = call(Method::GET, "/v1/me".into(), rosa_s.clone(), None).await;
    assert_eq!(status, StatusCode::OK, "her session goes on");
    let (_, mine) = call(Method::GET, "/v1/passkeys".into(), rosa_s.clone(), None).await;
    let passkeys = mine["passkeys"].as_array().unwrap().clone();
    assert_eq!(passkeys.len(), 2, "{mine}");
    assert_eq!(mine["recovery_codes_left"], 10);

    // Rosa removes the laptop's passkey, and then cannot remove her last.
    let laptop = passkeys[1]["id"].as_str().unwrap();
    let (status, _) = call(
        Method::DELETE,
        format!("/v1/passkeys/{laptop}"),
        rosa_s.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let phone = passkeys[0]["id"].as_str().unwrap();
    let (status, last) = call(
        Method::DELETE,
        format!("/v1/passkeys/{phone}"),
        rosa_s.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{last}");

    // The phone is lost: a link that removes the old ways in.
    let (status, made) = call(Method::POST, path.clone(), ben_s.clone(), link(true)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let (status, _) = call(Method::GET, "/v1/me".into(), rosa_s, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "her sessions ended");
    let mut rosa_new = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let (status, joined) = join_with(&addr, made["invite"].as_str().unwrap(), &mut rosa_new).await;
    assert_eq!(status, StatusCode::CREATED, "{joined}");
    assert_eq!(joined["person"]["id"], rosa.as_str());
    assert_eq!(
        joined["recovery_codes"].as_array().unwrap().len(),
        10,
        "new codes"
    );
    assert_eq!(joined["person"]["passkeys"], 1, "the lost one is gone");
    let again = http()
        .post(format!("{addr}/v1/passkeys/register/start"))
        .json(&json!({ "invite": made["invite"] }))
        .send()
        .await
        .unwrap();
    assert_eq!(again.status(), StatusCode::BAD_REQUEST, "a link works once");

    let (_, log) = call(Method::GET, "/v1/audit".into(), key, None).await;
    let made_links = log["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "person.sign_in_link_made")
        .count();
    assert_eq!(made_links, 2);
}

/// An admin makes a read-only key that expires tomorrow, sees who made it
/// and when it was last used, rotates it and revokes the old one; the old
/// key is refused, and the new one once it expires (RFC 0061, step 3).
#[tokio::test]
async fn an_admin_rotates_and_revokes_a_key_that_expires() {
    use reqwest::Method;
    let (addr, key, url) = start_on_db().await;
    let ada = signed_in_person(&addr, &key, "Ada").await;
    let db = connect(&url).await;
    let call = |method: Method, path: String, token: String, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(token);
        if let Some(body) = body {
            r = r.json(&body);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let tomorrow = chrono::Utc::now() + chrono::Duration::days(1);
    let body = json!({ "name": "Reports", "scopes": ["runs:read"], "expires_at": tomorrow });
    let (status, made) = call(Method::POST, "/v1/keys".into(), ada.clone(), Some(body)).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let (id, secret) = (
        made["key"]["id"].as_str().unwrap().to_string(),
        made["secret"].as_str().unwrap().to_string(),
    );
    assert_eq!(made["key"]["made_by"]["kind"], "person");
    assert!(made["key"]["last_used_at"].is_null());
    assert!(made["key"]["expires_at"].is_string());
    let past =
        json!({ "name": "Old", "scopes": ["runs:read"], "expires_at": "2020-01-01T00:00:00Z" });
    let (status, _) = call(Method::POST, "/v1/keys".into(), ada.clone(), Some(past)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "an expiry in the past");

    assert_eq!(
        call(Method::GET, "/v1/runs".into(), secret.clone(), None)
            .await
            .0,
        StatusCode::OK
    );
    let (_, list) = call(Method::GET, "/v1/keys".into(), ada.clone(), None).await;
    let listed = list["keys"]
        .as_array()
        .unwrap()
        .iter()
        .find(|k| k["id"] == id.as_str())
        .unwrap()
        .clone();
    assert!(listed["last_used_at"].is_string(), "{listed}");

    let (status, rotated) = call(
        Method::POST,
        format!("/v1/keys/{id}/rotate"),
        ada.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{rotated}");
    assert_eq!(rotated["key"]["name"], "Reports");
    assert_eq!(rotated["key"]["scopes"], json!(["runs:read"]));
    let new_secret = rotated["secret"].as_str().unwrap().to_string();
    let new_id = rotated["key"]["id"].as_str().unwrap().to_string();
    // Both work until the old one is revoked.
    assert_eq!(
        call(Method::GET, "/v1/runs".into(), secret.clone(), None)
            .await
            .0,
        StatusCode::OK
    );
    let (status, _) = call(
        Method::POST,
        format!("/v1/keys/{id}/rotate"),
        ada.clone(),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "rotated already");
    let (status, revoked) = call(Method::DELETE, format!("/v1/keys/{id}"), ada.clone(), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revoked["replaced_by"], new_id.as_str());
    assert_eq!(
        call(Method::GET, "/v1/runs".into(), secret, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(Method::GET, "/v1/runs".into(), new_secret.clone(), None)
            .await
            .0,
        StatusCode::OK
    );

    db.execute(
        "UPDATE agent_runtime.api_keys SET expires_at = now() - interval '1 second' WHERE id::text = $1",
        &[&new_id],
    )
    .await
    .unwrap();
    let (status, answer) = call(Method::GET, "/v1/runs".into(), new_secret, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(answer["error"]["code"], "key_expired", "{answer}");
}

/// A person's role is held by the server (RFC 0061, step 2): the first
/// person is an admin, people they invite are operators, an admin makes
/// one a viewer, who reads but makes no key, and the last admin keeps
/// their role.
#[tokio::test]
async fn a_viewer_reads_but_makes_no_key() {
    use reqwest::Method;
    let (addr, key, _) = start_on_db().await;
    let ada = signed_in_person(&addr, &key, "Ada").await;
    let vic = signed_in_person(&addr, &ada, "Vic").await;
    let call = |method: reqwest::Method, path: &str, token: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(token);
        if let Some(body) = body {
            r = r.json(&body);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };

    let (_, me) = call(Method::GET, "/v1/me", &ada, None).await;
    assert_eq!(me["role"], "admin", "{me}");
    assert!(
        me["scopes"]
            .as_array()
            .unwrap()
            .contains(&json!("keys:write"))
    );
    let (_, me) = call(Method::GET, "/v1/me", &vic, None).await;
    assert_eq!(me["role"], "operator", "invited by a person: {me}");
    let vic_id = me["person"]["id"].as_str().unwrap().to_string();
    assert_eq!(
        call(Method::GET, "/v1/me", &key, None).await.0,
        StatusCode::FORBIDDEN
    );

    // An operator neither changes roles nor makes keys.
    let role = format!("/v1/people/{vic_id}/role");
    let (status, _) = call(Method::PUT, &role, &vic, Some(json!({ "role": "admin" }))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, person) = call(Method::PUT, &role, &ada, Some(json!({ "role": "viewer" }))).await;
    assert_eq!(status, StatusCode::OK, "{person}");
    assert_eq!(person["role"], "viewer");
    let (_, me) = call(Method::GET, "/v1/me", &vic, None).await;
    assert_eq!(me["role"], "viewer");
    let scopes = me["scopes"].as_array().unwrap();
    assert!(scopes.contains(&json!("runs:read")) && !scopes.contains(&json!("files:read")));

    let new_key = json!({ "name": "Reports", "scopes": ["runs:read"] });
    let (status, answer) = call(Method::POST, "/v1/keys", &vic, Some(new_key.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("viewer")
    );
    let stop = json!({ "kind": "stop_all", "reason": "x" });
    assert_eq!(
        call(Method::POST, "/v1/holds", &vic, Some(stop)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(Method::GET, "/v1/runs", &vic, None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        call(Method::GET, "/v1/audit", &vic, None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        call(Method::GET, "/v1/memory/shared", &vic, None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(Method::POST, "/v1/keys", &ada, Some(new_key)).await.0,
        StatusCode::CREATED
    );

    // The last admin keeps their role, and stays.
    let me_ada = call(Method::GET, "/v1/me", &ada, None).await.1;
    let ada_id = me_ada["person"]["id"].as_str().unwrap();
    let mine = format!("/v1/people/{ada_id}/role");
    let (status, answer) = call(
        Method::PUT,
        &mine,
        &ada,
        Some(json!({ "role": "operator" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert!(
        answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("last admin")
    );

    let (_, audit) = call(
        Method::GET,
        "/v1/audit?action=person.role_changed",
        &ada,
        None,
    )
    .await;
    assert!(audit.to_string().contains("person.role_changed"), "{audit}");
}

/// Every person is told, urgently, when every agent is stopped and when
/// they are resumed; stopping needs no recent sign-in, resuming does
/// (RFC 0061, step 1).
#[tokio::test]
async fn everyone_is_told_when_every_agent_stops_and_resumes() {
    let (addr, key, url) = start_on_db().await;
    let ada = signed_in_person(&addr, &key, "Ada").await;
    let ben = signed_in_person(&addr, &ada, "Ben").await;
    let db = connect(&url).await;
    // Signed in a while ago: enough to stop, not to resume.
    db.execute(
        "UPDATE agent_runtime.sessions SET created_at = now() - interval '11 minutes'",
        &[],
    )
    .await
    .unwrap();
    let notices = |session: &str| {
        let r = http()
            .get(format!("{addr}/v1/notifications"))
            .bearer_auth(session)
            .send();
        async move { r.await.unwrap().json::<Value>().await.unwrap() }
    };

    let stop = http()
        .post(format!("{addr}/v1/holds"))
        .bearer_auth(&ada)
        .json(&json!({ "kind": "stop_all", "reason": "a tool sends the wrong mail" }))
        .send()
        .await
        .unwrap();
    assert_eq!(stop.status(), StatusCode::CREATED);
    let hold: Value = stop.json().await.unwrap();
    let id = hold["id"].as_str().unwrap();
    for session in [&ada, &ben] {
        let told = notices(session).await;
        let first = &told["notifications"][0];
        assert_eq!(first["title"], "Every agent is stopped", "{told}");
        assert_eq!(first["severity"], "urgent");
        assert!(
            first["body"]
                .as_str()
                .unwrap()
                .starts_with("a tool sends the wrong mail")
        );
        assert_eq!(told["urgent"], 1);
    }

    let resume = |session: String| {
        let r = http()
            .delete(format!("{addr}/v1/holds/{id}"))
            .bearer_auth(session)
            .send();
        async move {
            let r = r.await.unwrap();
            let status = r.status();
            (status, r.text().await.unwrap())
        }
    };
    let (status, answer) = resume(ben.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(answer.contains("sign_in_again"), "{answer}");

    // Signed in again: Ben resumes them, and the stop's notice is over.
    db.execute("UPDATE agent_runtime.sessions SET created_at = now()", &[])
        .await
        .unwrap();
    assert_eq!(resume(ben.clone()).await.0, StatusCode::NO_CONTENT);
    let told = notices(&ada).await;
    assert_eq!(
        told["notifications"][0]["title"], "Every agent is resumed",
        "{told}"
    );
    assert!(
        !told["notifications"][1]["acknowledged_at"].is_null(),
        "{told}"
    );
}

/// A session signed in for a while ago gives no one a way in: the person
/// signs in again first.
#[tokio::test]
async fn an_older_session_gives_no_one_a_way_in() {
    let (addr, key, url) = start_on_db().await;
    let session = signed_in_person(&addr, &key, "Ada").await;
    let db = connect(&url).await;
    let ask = |path: &str, body: Value| {
        let r = http()
            .post(format!("{addr}{path}"))
            .bearer_auth(&session)
            .json(&body)
            .send();
        async move {
            let r = r.await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap())
        }
    };
    let gives = [
        ("/v1/passkeys/add/start", json!({})),
        ("/v1/recovery-codes", json!({})),
        ("/v1/keys", json!({ "name": "x", "scopes": ["runs:read"] })),
        ("/v1/sessions", json!({ "name": "Phone" })),
        ("/v1/people", json!({ "name": "Ben" })),
    ];
    for (path, body) in &gives {
        let (status, answer) = ask(path, body.clone()).await;
        assert!(status.is_success(), "{path}: {answer}");
    }
    db.execute(
        "UPDATE agent_runtime.sessions SET created_at = now() - interval '11 minutes'",
        &[],
    )
    .await
    .unwrap();
    for (path, body) in &gives {
        let (status, answer) = ask(path, body.clone()).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(answer["error"]["code"], "sign_in_again", "{path}");
    }
    let put = http()
        .put(format!(
            "{addr}/v1/connectors/web/secrets/brave_search_api_key"
        ))
        .bearer_auth(&session)
        .json(&json!({ "value": "x" }))
        .send()
        .await
        .unwrap();
    assert_eq!(put.status(), StatusCode::FORBIDDEN, "nor changes a key");
    // Nor applies a plugin's plan, which changes what agents read (RFC 0064):
    // refused before the plan is looked for.
    let (status, answer) = ask(
        "/v1/plugins/plans/no-such-plan/apply",
        json!({ "fingerprint": "x" }),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{answer}");
    assert_eq!(answer["error"]["code"], "sign_in_again", "{answer}");
    // Everything else goes on.
    let read = http()
        .get(format!("{addr}/v1/passkeys"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap();
    assert_eq!(read.status(), StatusCode::OK);
}

/// RFC 0010: a passkey session is renewed while used, 12 hours from its
/// last use and at most 7 days from its ceremony; one used every hour for
/// 13 hours is still accepted.
#[tokio::test]
async fn a_passkey_session_is_renewed_while_used() {
    let (addr, key, url) = start_on_db().await;
    let session = signed_in_person(&addr, &key, "Ada").await;
    let db = connect(&url).await;
    // Only the session signing in opened; registering opened one too.
    db.execute(
        "UPDATE agent_runtime.sessions SET ended_at = now() WHERE id <>
             (SELECT id FROM agent_runtime.sessions ORDER BY created_at DESC LIMIT 1)",
        &[],
    )
    .await
    .unwrap();
    let ask = || {
        let r = http()
            .get(format!("{addr}/v1/sessions"))
            .bearer_auth(&session)
            .send();
        async move { r.await.unwrap().status() }
    };
    // Signed in 13 hours ago, last used an hour ago: past the old 12 hours
    // from the ceremony, but within 12 of its last use.
    db.execute(
        "UPDATE agent_runtime.sessions SET created_at = now() - interval '13 hours',
             last_used_at = now() - interval '1 hour', expires_at = now() + interval '7 days'
         WHERE ended_at IS NULL",
        &[],
    )
    .await
    .unwrap();
    assert_eq!(ask().await, StatusCode::OK);
    let hours: f64 = db
        .query_one(
            "SELECT extract(epoch FROM least(expires_at, last_used_at + interval '12 hours') - now())::float8
                 / 3600 FROM agent_runtime.sessions WHERE ended_at IS NULL",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(
        (11.9..=12.0).contains(&hours),
        "renewed to 12 hours: {hours}"
    );

    // Near its seventh day, it is renewed no further than the seventh day.
    db.execute(
        "UPDATE agent_runtime.sessions SET created_at = now() - interval '7 days' + interval '1 hour',
             expires_at = now() + interval '1 hour', last_used_at = now() - interval '1 hour'
         WHERE ended_at IS NULL",
        &[],
    )
    .await
    .unwrap();
    assert_eq!(ask().await, StatusCode::OK);
    let hours: f64 = db
        .query_one(
            "SELECT extract(epoch FROM least(expires_at, last_used_at + interval '12 hours') - now())::float8
                 / 3600 FROM agent_runtime.sessions WHERE ended_at IS NULL",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(hours <= 1.0, "at most 7 days from the ceremony: {hours}");
}

/// RFC 0013: an agent's own policy may make a tool ask first, though the
/// project lets every other agent call it straight away.
#[tokio::test]
async fn an_agent_may_be_made_to_ask_first() {
    let fake = common::Fake::start().await;
    let (addr, key, _db) = start_on_db().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, done) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    let added = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(&key)
        .json(&json!({ "name": "posts.publish", "kind": "webhook", "url": app }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let set = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(
            &json!({ "instructions": "Publish posts.", "profile_id": profile, "model": "qwen2.5:7b",
                       "daily_budget_usd": 5.0, "tools": ["posts.publish"],
                       "ask_first": ["posts.publish"] }),
        )
        .send()
        .await
        .unwrap();
    assert!(set.status().is_success(), "{}", set.text().await.unwrap());

    let run = ask_run(&addr, &key, &agent, "hang around").await;
    let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
    let session = started["session_id"].as_str().unwrap();
    let service = fake.manifest(session)["tools"]["services"][0].clone();
    let (_, proposed) = mcp(
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
        session,
        "tools/call",
        json!({ "name": "posts.publish", "arguments": { "text": "Launch day" } }),
    )
    .await;
    assert_eq!(
        proposed["result"]["structuredContent"]["status"], "pending",
        "{proposed}"
    );
    assert_eq!(
        done.load(Ordering::Relaxed),
        0,
        "nothing is done before approval"
    );
}

/// A stand-in for Google: its token, revocation and Drive addresses,
/// keeping what each was sent. A code is exchanged once its verifier
/// matches the challenge the sign-in sent; the first access token runs
/// out at once, so the first call refreshes it.
async fn fake_google(
    challenge: Arc<std::sync::Mutex<String>>,
) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    use axum::extract::Form;
    use axum::http::HeaderMap;
    use base64::Engine as _;
    use sha2::Digest as _;
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let (s1, s2, s3, s4, s5) = (
        seen.clone(),
        seen.clone(),
        seen.clone(),
        seen.clone(),
        seen.clone(),
    );
    let app = axum::Router::new()
        .route(
            "/token",
            axum::routing::post(move |Form(f): Form<std::collections::HashMap<String, String>>| {
                let seen = s1.clone();
                let challenge = challenge.clone();
                async move {
                    seen.lock().unwrap().push(format!("token {}", f["grant_type"]));
                    let answer = match f["grant_type"].as_str() {
                        "authorization_code" => {
                            let made = base64::engine::general_purpose::URL_SAFE_NO_PAD
                                .encode(sha2::Sha256::digest(f["code_verifier"].as_bytes()));
                            if f["code"] != "c1" || f["client_id"] != "app-1" || f["client_secret"] != "s-1" || made != *challenge.lock().unwrap() {
                                return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "invalid_grant" })));
                            }
                            json!({ "access_token": "at-1", "refresh_token": "rt-1", "expires_in": 1,
                                    "scope": "https://www.googleapis.com/auth/drive.file" })
                        }
                        "refresh_token" if f["refresh_token"] == "rt-1" => {
                            json!({ "access_token": "at-2", "expires_in": 3600 })
                        }
                        _ => return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "invalid_grant" }))),
                    };
                    (StatusCode::OK, axum::Json(answer))
                }
            }),
        )
        .route(
            "/revoke",
            axum::routing::post(move |Form(f): Form<std::collections::HashMap<String, String>>| {
                let seen = s2.clone();
                async move {
                    seen.lock().unwrap().push(format!("revoke {}", f["token"]));
                    StatusCode::OK
                }
            }),
        )
        .route(
            "/drive/v3/files",
            axum::routing::get(
                move |headers: HeaderMap,
                      axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>| {
                    let seen = s3.clone();
                    async move {
                        let bearer = headers.get("authorization").unwrap().to_str().unwrap().to_string();
                        seen.lock().unwrap().push(format!("files {bearer} {}", q["q"]));
                        // A folder whose listing Google refuses the token for, as
                        // when a person takes the app's access away.
                        if q["q"].contains("fold-401") {
                            return (StatusCode::UNAUTHORIZED, axum::Json(json!({ "error": { "code": 401, "message": "Invalid Credentials" } })));
                        }
                        (StatusCode::OK, axum::Json(json!({ "files": [{ "id": "d1", "name": "Launch notes" }] })))
                    }
                },
            )
            .post(move |headers: HeaderMap, axum::Json(made): axum::Json<Value>| {
                let seen = s4.clone();
                async move {
                    let bearer = headers.get("authorization").unwrap().to_str().unwrap().to_string();
                    let name = made["name"].as_str().unwrap();
                    // Where it is put, unless the top of the Drive.
                    let parent = made["parents"][0].as_str().unwrap_or("root");
                    let within = if parent == "root" { String::new() } else { format!(" in {parent}") };
                    seen.lock().unwrap().push(format!("make {bearer} {name}{within}"));
                    let id = if name == "Agents" { "fold-1".to_string() } else { format!("fold-{}", name.to_lowercase()) };
                    axum::Json(json!({ "id": id }))
                }
            }),
        )
        .route(
            "/fal-ai/flux/schnell",
            // An image made inline, as sync_mode asks: "PNG", as a data URI.
            axum::routing::post(|| async {
                axum::Json(json!({ "images": [{ "url": "data:image/png;base64,UE5H",
                    "width": 1024, "height": 768 }], "seed": 7 }))
            }),
        )
        .route(
            "/upload/drive/v3/files",
            axum::routing::post(move |headers: HeaderMap, body: axum::body::Bytes| {
                let seen = s5.clone();
                async move {
                    let bearer = headers.get("authorization").unwrap().to_str().unwrap().to_string();
                    let text = String::from_utf8_lossy(&body).to_string();
                    // The metadata part, then the file's.
                    let meta: Value = text
                        .split("\r\n\r\n")
                        .nth(1)
                        .and_then(|m| m.split("\r\n--").next())
                        .and_then(|m| serde_json::from_str(m).ok())
                        .unwrap();
                    let file = text.split("\r\n\r\n").nth(2).unwrap().split("\r\n--").next().unwrap().to_string();
                    seen.lock().unwrap().push(format!(
                        "upload {bearer} {} in {} {} {file}",
                        meta["name"].as_str().unwrap(),
                        meta["parents"][0].as_str().unwrap(),
                        meta["mimeType"].as_str().unwrap()
                    ));
                    axum::Json(json!({ "id": "up-1", "name": meta["name"],
                        "webViewLink": "https://drive.example/up-1" }))
                }
            }),
        )
        .route(
            "/drive/v3/changes/startPageToken",
            axum::routing::get(|| async { axum::Json(json!({ "startPageToken": "t1" })) }),
        )
        .route(
            "/drive/v3/changes",
            axum::routing::get(
                |axum::extract::Query(q): axum::extract::Query<std::collections::HashMap<String, String>>| async move {
                    axum::Json(match q["pageToken"].as_str() {
                        "t1" => json!({ "changes": [{ "fileId": "up-1", "removed": false,
                            "file": { "name": "pricing.md", "parents": ["fold-1"] } }],
                            "newStartPageToken": "t2" }),
                        _ => json!({ "changes": [], "newStartPageToken": "t2" }),
                    })
                },
            ),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, seen)
}

/// RFC 0013 step 3: a person signs the project in to Google Drive on
/// Google's own page; the broker exchanges the code with the verifier only
/// it holds, keeps the tokens, refreshes them when they run out, and
/// revokes them when the person signs out. No answer or audit event holds
/// a token.
#[tokio::test]
async fn a_person_signs_in_to_google_drive() {
    let challenge = Arc::new(std::sync::Mutex::new(String::new()));
    let (google, seen) = fake_google(challenge.clone()).await;
    let s = start_with_google(&google).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };

    // The application gives its Google app with its key, at every start:
    // recorded once. A project's own app is a person's, and wins.
    for _ in 0..2 {
        let (status, why) = send(
            reqwest::Method::PUT,
            "/v1/sign-in-apps/google/application",
            key,
            Some(json!({ "client_id": "app-1", "client_secret": "s-1" })),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "{why}");
    }
    let (_, apps) = send(reqwest::Method::GET, "/v1/sign-in-apps", key, None).await;
    assert_eq!(
        apps["apps"][0],
        json!({ "provider": "google", "title": "Google", "connectors": ["google_drive", "gmail", "gmail_inbox", "google_sheets"],
                "own": false, "application": true, "using": "application" })
    );
    let (status, _) = send(
        reqwest::Method::PUT,
        "/v1/sign-in-apps/google/own",
        key,
        Some(json!({ "client_id": "app-2" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the project's own is a person's"
    );
    let (status, _) = send(
        reqwest::Method::PUT,
        "/v1/sign-in-apps/github/application",
        key,
        Some(json!({ "client_id": "app-3" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "GitHub takes a key");
    let (status, _) = send(
        reqwest::Method::PUT,
        "/v1/sign-in-apps/google/own",
        &session,
        Some(json!({ "client_id": "app-2" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, started) = send(
        reqwest::Method::POST,
        "/v1/connections/google_drive/sign-in",
        &session,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert!(
        started["url"].as_str().unwrap().contains("client_id=app-2"),
        "{started}"
    );
    let (status, _) = send(
        reqwest::Method::DELETE,
        "/v1/sign-in-apps/google/own",
        &session,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, apps) = send(reqwest::Method::GET, "/v1/sign-in-apps", key, None).await;
    assert_eq!(apps["apps"][0]["using"], "application");

    // Then a sign-in: never a token given by hand.
    let (status, why) = send(
        reqwest::Method::PUT,
        "/v1/connections/google_drive/secrets/google_tokens",
        &session,
        Some(json!({ "value": "made-up" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    let (status, _) = send(
        reqwest::Method::POST,
        "/v1/connections/google_drive/sign-in",
        key,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's, never a key's");
    let (status, _) = send(
        reqwest::Method::POST,
        "/v1/connections/google_drive/sign-in",
        &session,
        Some(json!({ "return_to": "https://elsewhere.example/" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "back only to this machine");
    let (status, started) = send(
        reqwest::Method::POST,
        "/v1/connections/google_drive/sign-in",
        &session,
        Some(json!({ "return_to": "http://localhost:7070/connectors/google" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let url = reqwest::Url::parse(started["url"].as_str().unwrap()).unwrap();
    assert!(
        url.as_str().starts_with(&format!("{google}/authorize?")),
        "{url}"
    );
    let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(q["client_id"], "app-1");
    assert_eq!(q["scope"], "https://www.googleapis.com/auth/drive.file");
    assert_eq!(q["access_type"], "offline");
    assert_eq!(q["redirect_uri"], format!("{addr}/v1/oauth/callback"));
    *challenge.lock().unwrap() = q["code_challenge"].clone();

    // Google sends the person back. A state not begun here is refused; the
    // right one is taken once, and the person goes back to the app.
    let browser = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let back = |state: &str| {
        browser
            .get(format!("{addr}/v1/oauth/callback?state={state}&code=c1"))
            .send()
    };
    let wrong = back("not-a-state").await.unwrap();
    assert!(wrong.text().await.unwrap().contains("Not signed in"));
    let done = back(&q["state"]).await.unwrap();
    assert_eq!(done.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        done.headers()["location"],
        "http://localhost:7070/connectors/google?signed_in=google_drive"
    );
    let again = back(&q["state"]).await.unwrap();
    assert!(
        again.text().await.unwrap().contains("Not signed in"),
        "used once"
    );
    let (_, listed) = send(reqwest::Method::GET, "/v1/connections", key, None).await;
    let drive = listed["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "google_drive")
        .unwrap()
        .clone();
    assert_eq!(
        drive["secrets"][0],
        json!({ "name": "google_tokens", "set": true })
    );
    // It signs in on Google's page; a connector given a key does not.
    assert_eq!(drive["signs_in"], true);
    let web = listed["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "web")
        .unwrap();
    assert_eq!(web["signs_in"], false);

    // Signing in made the folder its actions are kept to. Only a person
    // may move it; the application may change what is anyone's.
    let folder = drive["settings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "folder")
        .unwrap()
        .clone();
    assert_eq!(folder["value"], "fold-1", "{drive}");
    let (status, _) = send(
        reqwest::Method::PUT,
        "/v1/connections/google_drive/settings",
        key,
        Some(json!({ "folder": "fold-2" })),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "the folder is a person's to move"
    );
    let (status, why) = send(
        reqwest::Method::PUT,
        "/v1/connections/google_drive/settings",
        key,
        Some(json!({ "folder": "fold-1", "folder_name": "Desk" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");

    // An application's call: the first token has run out, so the broker
    // refreshes it first; the second call uses the new one as it is.
    let (status, _) = send(
        reqwest::Method::PUT,
        "/v1/connections/google_drive/application-actions",
        &session,
        Some(json!({ "actions": ["google_drive.files"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    for _ in 0..2 {
        let (status, files) = send(
            reqwest::Method::POST,
            "/v1/connections/google_drive/calls",
            key,
            Some(json!({ "action": "google_drive.files", "input": {} })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{files}");
        assert_eq!(files["files"][0]["name"], "Launch notes");
    }

    // Signing out revokes the tokens at Google and forgets them here.
    let (status, _) = send(
        reqwest::Method::DELETE,
        "/v1/connections/google_drive/secrets/google_tokens",
        &session,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(
        *seen.lock().unwrap(),
        [
            "token authorization_code",
            "make Bearer at-1 Agents",
            "token refresh_token",
            "files Bearer at-2 'fold-1' in parents and trashed = false",
            "files Bearer at-2 'fold-1' in parents and trashed = false",
            "revoke rt-1",
        ]
    );
    let (_, audit) = send(reqwest::Method::GET, "/v1/audit?limit=300", key, None).await;
    let audit = audit.to_string();
    assert!(audit.contains("signed_in"), "the sign-in is recorded");
    let sets = audit.matches("sign_in_app.set").count();
    assert_eq!(sets, 2, "the application's once, the project's own once");
    for token in ["at-1", "at-2", "rt-1", "s-1"] {
        assert!(!audit.contains(token), "{token} in the audit chain");
    }
}

/// RFC 0016: a person chooses a Drive folder they have in Google's picker
/// as they sign in, and it becomes the connection's folder, none made. A
/// sign-in the service refuses is recorded, told to the project's people
/// once and listed, until a person signs in again. A connection's day's
/// limit refuses the call past it.
#[tokio::test]
async fn a_connections_upkeep() {
    let challenge = Arc::new(std::sync::Mutex::new(String::new()));
    let (google, seen) = fake_google(challenge.clone()).await;
    let s = start_with_google(&google).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let (status, _) = send(
        reqwest::Method::PUT,
        "/v1/sign-in-apps/google/application",
        key,
        Some(json!({ "client_id": "app-1", "client_secret": "s-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let browser = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    // Signs in choosing `folder` in the picker: answers the page's query.
    let sign_in = |folder: &'static str| {
        let (challenge, browser, session) = (challenge.clone(), browser.clone(), session.clone());
        async move {
            let (status, started) = send(
                reqwest::Method::POST,
                "/v1/connections/google_drive/sign-in",
                &session,
                Some(json!({ "pick": true })),
            )
            .await;
            assert_eq!(status, StatusCode::OK, "{started}");
            let url = reqwest::Url::parse(started["url"].as_str().unwrap()).unwrap();
            let q: std::collections::HashMap<String, String> =
                url.query_pairs().into_owned().collect();
            *challenge.lock().unwrap() = q["code_challenge"].clone();
            let done = browser
                .get(format!(
                    "{addr}/v1/oauth/callback?state={}&code=c1&picked_file_ids={folder},other",
                    q["state"]
                ))
                .send()
                .await
                .unwrap();
            let page = done.text().await.unwrap();
            assert!(page.contains("Signed in"), "{folder}: {page}");
            q
        }
    };
    let q = sign_in("fold-401").await;
    assert_eq!(q["trigger_onepick"], "true");
    assert_eq!(q["allow_folder_selection"], "true");
    assert_eq!(q["mimetypes"], "application/vnd.google-apps.folder");
    let folder_of = |listed: &Value| {
        listed["connections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["name"] == "google_drive")
            .unwrap()
            .clone()
    };
    let (_, listed) = send(reqwest::Method::GET, "/v1/connections", key, None).await;
    let drive = folder_of(&listed);
    assert!(
        drive["settings"]
            .to_string()
            .contains("\"value\":\"fold-401\""),
        "the folder chosen: {drive}"
    );
    assert_eq!(drive["sign_in_lapsed"], Value::Null);
    assert!(
        !seen.lock().unwrap().iter().any(|l| l.starts_with("make")),
        "no folder made when one is chosen"
    );

    // Google refuses the token: the call says to sign in again, and the
    // lapse is listed and told of, once.
    let (status, _) = send(
        reqwest::Method::PUT,
        "/v1/connections/google_drive/application-actions",
        &session,
        Some(json!({ "actions": ["google_drive.files"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let call = || {
        send(
            reqwest::Method::POST,
            "/v1/connections/google_drive/calls",
            key,
            Some(json!({ "action": "google_drive.files", "input": {} })),
        )
    };
    for _ in 0..2 {
        let (status, why) = call().await;
        assert!(!status.is_success());
        assert!(why.to_string().contains("sign in again"), "{why}");
    }
    let (_, listed) = send(reqwest::Method::GET, "/v1/connections", key, None).await;
    let lapsed = folder_of(&listed)["sign_in_lapsed"].clone();
    assert!(lapsed["why"].as_str().unwrap().contains("401"), "{lapsed}");
    let (_, notices) = send(reqwest::Method::GET, "/v1/notifications", &session, None).await;
    let told = notices
        .to_string()
        .matches("Google Drive needs you to sign in again")
        .count();
    assert_eq!(told, 1, "told once: {notices}");

    // Signing in again, with another folder, clears it, and calls work.
    sign_in("fold-9").await;
    let (_, listed) = send(reqwest::Method::GET, "/v1/connections", key, None).await;
    assert_eq!(folder_of(&listed)["sign_in_lapsed"], Value::Null);
    let (status, files) = call().await;
    assert_eq!(status, StatusCode::OK, "{files}");

    // A day's limit: the defaults until a person sets them, a person's
    // alone, and the call past it refused.
    let (status, limits) = send(
        reqwest::Method::GET,
        "/v1/connections/google_drive/limits",
        key,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        limits,
        json!({ "per_run": 50, "per_day": 500, "set": false })
    );
    let set = json!({ "per_run": 1, "per_day": 2 });
    let (status, _) = send(
        reqwest::Method::PUT,
        "/v1/connections/google_drive/limits",
        key,
        Some(set.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's alone");
    let (status, why) = send(
        reqwest::Method::PUT,
        "/v1/connections/google_drive/limits",
        &session,
        Some(json!({ "per_run": 5, "per_day": 2 })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    let (status, limits) = send(
        reqwest::Method::PUT,
        "/v1/connections/google_drive/limits",
        &session,
        Some(set),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{limits}");
    assert_eq!(limits["set"], true);
    // Two calls today already: the first refused one and the one that
    // worked count as the application's calls.
    let (status, why) = call().await;
    assert!(!status.is_success());
    assert!(why.to_string().contains("2 calls a day"), "{why}");
}

/// RFC 0017: a second Drive folder signs in with the first's sign-in. It
/// is made inside the first folder without signing in again, its calls
/// use the first's tokens and its own folder, and its keys are changed
/// only where they are kept.
#[tokio::test]
async fn a_folder_signed_in_with_another() {
    let challenge = Arc::new(std::sync::Mutex::new(String::new()));
    let (google, seen) = fake_google(challenge.clone()).await;
    let s = start_with_google(&google).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let (status, _) = send(
        reqwest::Method::PUT,
        "/v1/sign-in-apps/google/application",
        key,
        Some(json!({ "client_id": "app-1", "client_secret": "s-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    // The first folder, made at sign-in.
    let (status, started) = send(
        reqwest::Method::POST,
        "/v1/connections/google_drive/sign-in",
        &session,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let url = reqwest::Url::parse(started["url"].as_str().unwrap()).unwrap();
    let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
    *challenge.lock().unwrap() = q["code_challenge"].clone();
    let page = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap()
        .get(format!(
            "{addr}/v1/oauth/callback?state={}&code=c1",
            q["state"]
        ))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains("Signed in"), "{page}");

    // A second folder on the first's sign-in: a person's alone, of the
    // same connector, and never on a connection that borrows itself.
    let add = |name: &str, from: &str| {
        send(
            reqwest::Method::POST,
            "/v1/connections",
            &session,
            Some(json!({ "connector": "google_drive", "name": name, "keys_from": from })),
        )
    };
    let (status, why) = add("marketing_drive", "bluesky").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "another connector: {why}");
    let (status, why) = add("marketing_drive", "nowhere").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "no such connection: {why}");
    let (status, added) = add("marketing_drive", "google_drive").await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    assert_eq!(added["keys_from"], "google_drive");
    let (status, why) = add("sales_drive", "marketing_drive").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "one step only: {why}");

    // Its folder is made inside the first, with the first's tokens,
    // refreshed as they ran out; making it again makes nothing.
    let (status, why) = send(
        reqwest::Method::PUT,
        "/v1/connections/marketing_drive/settings",
        &session,
        Some(json!({ "folder_name": "Marketing", "parent": "fold-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    let make = || {
        send(
            reqwest::Method::POST,
            "/v1/connections/marketing_drive/make",
            &session,
            None,
        )
    };
    let (status, _) = send(
        reqwest::Method::POST,
        "/v1/connections/marketing_drive/make",
        key,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's alone");
    let (status, made) = make().await;
    assert_eq!(status, StatusCode::OK, "{made}");
    assert_eq!(made["made"], json!({ "folder": "fold-marketing" }));
    assert!(
        seen.lock()
            .unwrap()
            .contains(&"make Bearer at-2 Marketing in fold-1".to_string()),
        "{:?}",
        seen.lock().unwrap()
    );
    let (status, again) = make().await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["made"], json!({}));

    // Listed with where its keys are, set because the first's are.
    let (_, listed) = send(reqwest::Method::GET, "/v1/connections", key, None).await;
    let marketing = listed["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "marketing_drive")
        .unwrap()
        .clone();
    assert_eq!(marketing["keys_from"], "google_drive");
    assert_eq!(marketing["secrets"][0]["set"], true, "{marketing}");

    // Its calls use the first's tokens in its own folder.
    let (status, why) = send(
        reqwest::Method::PUT,
        "/v1/connections/marketing_drive/application-actions",
        &session,
        Some(json!({ "actions": ["google_drive.files"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    let (status, files) = send(
        reqwest::Method::POST,
        "/v1/connections/marketing_drive/calls",
        key,
        Some(json!({ "action": "google_drive.files", "input": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{files}");
    assert!(
        seen.lock().unwrap().contains(
            &"files Bearer at-2 'fold-marketing' in parents and trashed = false".to_string()
        ),
        "{:?}",
        seen.lock().unwrap()
    );

    // Its keys are the first's: neither set nor removed through it.
    let (status, why) = send(
        reqwest::Method::DELETE,
        "/v1/connections/marketing_drive/secrets/google_tokens",
        &session,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");

    // Removing it leaves the first's sign-in.
    let (status, _) = send(
        reqwest::Method::DELETE,
        "/v1/connections/marketing_drive",
        &session,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, listed) = send(reqwest::Method::GET, "/v1/connections", key, None).await;
    let drive = listed["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "google_drive")
        .unwrap()
        .clone();
    assert_eq!(drive["secrets"][0]["set"], true, "{drive}");
    assert!(
        !seen.lock().unwrap().iter().any(|l| l.starts_with("revoke")),
        "never signed out"
    );
}

/// A stand-in MCP server with its own sign-in: its metadata, a client
/// registration, a token address that checks the PKCE verifier and the
/// resource, and two tools, one that reads and one that deletes. The first
/// access token runs out at once, so the first call refreshes it.
async fn fake_mcp(
    challenge: Arc<std::sync::Mutex<String>>,
) -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    use axum::extract::Form;
    use axum::http::{HeaderMap, header};
    use axum::response::IntoResponse;
    use base64::Engine as _;
    use sha2::Digest as _;
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (b1, b2, b3) = (base.clone(), base.clone(), base.clone());
    let (s1, s2) = (seen.clone(), seen.clone());
    let app = axum::Router::new()
        .route(
            "/mcp",
            axum::routing::post(move |headers: HeaderMap, axum::Json(m): axum::Json<Value>| {
                let (base, seen) = (b1.clone(), s1.clone());
                async move {
                    let bearer = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or_default()
                        .to_string();
                    if bearer != "Bearer at-2" && bearer != "Bearer at-1" {
                        let how = format!("Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource/mcp\"");
                        return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, how)]).into_response();
                    }
                    let id = m["id"].clone();
                    let reply = |r: Value| axum::Json(json!({ "jsonrpc": "2.0", "id": id, "result": r })).into_response();
                    match m["method"].as_str().unwrap_or_default() {
                        "initialize" => reply(json!({ "protocolVersion": "2025-06-18", "capabilities": {} })),
                        "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
                        "tools/list" => reply(json!({ "tools": [
                            { "name": "list_issues", "title": "List issues", "description": "Lists the team's issues.",
                              "inputSchema": { "type": "object" }, "annotations": { "readOnlyHint": true } },
                            { "name": "delete-issue", "description": "Deletes an issue.",
                              "inputSchema": { "type": "object", "properties": { "id": { "type": "string" } } } },
                        ] })),
                        "tools/call" => {
                            seen.lock().unwrap().push(format!("call {} {bearer}", m["params"]["name"].as_str().unwrap()));
                            reply(json!({ "content": [{ "type": "text", "text": "ENG-1 Crossing the river" }] }))
                        }
                        _ => StatusCode::BAD_REQUEST.into_response(),
                    }
                }
            }),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            axum::routing::get(move || {
                let base = b2.clone();
                async move {
                    axum::Json(json!({ "resource": format!("{base}/mcp"), "authorization_servers": [base],
                                       "scopes_supported": ["read"] }))
                }
            }),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            axum::routing::get(move || {
                let base = b3.clone();
                async move {
                    axum::Json(json!({
                        "issuer": base, "authorization_endpoint": format!("{base}/authorize"),
                        "token_endpoint": format!("{base}/token"), "registration_endpoint": format!("{base}/register"),
                        "code_challenge_methods_supported": ["S256"],
                    }))
                }
            }),
        )
        .route(
            "/register",
            axum::routing::post(|axum::Json(r): axum::Json<Value>| async move {
                assert_eq!(r["client_name"], "Desk");
                (StatusCode::CREATED, axum::Json(json!({ "client_id": "dyn-1" })))
            }),
        )
        .route(
            "/token",
            axum::routing::post(move |Form(f): Form<std::collections::HashMap<String, String>>| {
                let (seen, challenge) = (s2.clone(), challenge.clone());
                async move {
                    seen.lock().unwrap().push(format!("token {}", f["grant_type"]));
                    let fine_resource = f.get("resource").is_some_and(|r| r.ends_with("/mcp"));
                    let answer = match f["grant_type"].as_str() {
                        "authorization_code" => {
                            let made = base64::engine::general_purpose::URL_SAFE_NO_PAD
                                .encode(sha2::Sha256::digest(f["code_verifier"].as_bytes()));
                            if f["client_id"] != "dyn-1" || !fine_resource || made != *challenge.lock().unwrap() {
                                return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "invalid_grant" })));
                            }
                            json!({ "access_token": "at-1", "refresh_token": "rt-1", "expires_in": 1 })
                        }
                        "refresh_token" if f["refresh_token"] == "rt-1" && fine_resource => {
                            json!({ "access_token": "at-2", "expires_in": 3600 })
                        }
                        _ => return (StatusCode::BAD_REQUEST, axum::Json(json!({ "error": "invalid_grant" }))),
                    };
                    (StatusCode::OK, axum::Json(answer))
                }
            }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, seen)
}

/// RFC 0013 step 4: a person adds an MCP server by its address and signs
/// in on its own page; the broker registers the application with it,
/// keeps the tokens and lists its tools, each off. Switched on, a tool is
/// an agent's like a connector's action; one that deletes only by a
/// person. The agent's call goes through the broker, which refreshes the
/// tokens; no answer holds one.
#[tokio::test]
async fn an_agent_uses_an_mcp_servers_tools() {
    let challenge = Arc::new(std::sync::Mutex::new(String::new()));
    let (server, seen) = fake_mcp(challenge.clone()).await;
    let fake = common::Fake::start().await;
    let st = start_with_google(&server).await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;
    let new = json!({ "name": "tracker", "url": format!("{server}/mcp"), "title": "Tracker",
                      "category": "work", "client_name": "Desk" });
    let (status, _) = send(Method::POST, "/v1/mcp-servers", key, Some(new.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's, never a key's");
    let (status, added) = send(Method::POST, "/v1/mcp-servers", &session, Some(new.clone())).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    let (status, _) = send(Method::POST, "/v1/mcp-servers", &session, Some(new)).await;
    assert_eq!(status, StatusCode::CONFLICT, "one connection per name");

    let (status, started) = send(
        Method::POST,
        "/v1/mcp-servers/tracker/sign-in",
        &session,
        Some(json!({ "return_to": "http://localhost:7070/connectors/tracker" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let url = reqwest::Url::parse(started["url"].as_str().unwrap()).unwrap();
    assert!(
        url.as_str().starts_with(&format!("{server}/authorize?")),
        "{url}"
    );
    let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(q["client_id"], "dyn-1");
    assert_eq!(q["resource"], format!("{server}/mcp"));
    *challenge.lock().unwrap() = q["code_challenge"].clone();
    let browser = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let done = browser
        .get(format!(
            "{addr}/v1/oauth/callback?state={}&code=c1",
            q["state"]
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(
        done.status(),
        StatusCode::SEE_OTHER,
        "{:?}",
        done.text().await
    );

    let (_, listed) = send(Method::GET, "/v1/mcp-servers", key, None).await;
    let tracker = &listed["servers"][0];
    assert_eq!(tracker["signed_in"], true, "{listed}");
    assert_eq!(
        tracker["tools"],
        json!([
            { "name": "tracker.delete_issue", "tool": "delete-issue", "title": null,
              "description": "Deletes an issue.", "level": "destructive", "on": false },
            { "name": "tracker.list_issues", "tool": "list_issues", "title": "List issues",
              "description": "Lists the team's issues.", "level": "read", "on": false },
        ])
    );

    // RFC 0073: a remote server's fact hosts start as its own host; a
    // person changes them, an application's key never does.
    assert_eq!(tracker["fact_hosts"], json!(["127.0.0.1"]), "{listed}");
    let hosts = json!({ "fact_hosts": ["github.com", "github.com", "api.github.com"] });
    let (status, _) = send(
        Method::PUT,
        "/v1/mcp-servers/tracker/fact-hosts",
        key,
        Some(hosts.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's, never a key's");
    let (status, bad) = send(
        Method::PUT,
        "/v1/mcp-servers/tracker/fact-hosts",
        &session,
        Some(json!({ "fact_hosts": ["https://github.com/acme"] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
    let (status, set) = send(
        Method::PUT,
        "/v1/mcp-servers/tracker/fact-hosts",
        &session,
        Some(hosts),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    assert_eq!(set["fact_hosts"], json!(["github.com", "api.github.com"]));
    let (_, listed) = send(Method::GET, "/v1/mcp-servers", key, None).await;
    assert_eq!(
        listed["servers"][0]["fact_hosts"],
        json!(["github.com", "api.github.com"])
    );
    let (_, audit) = send(Method::GET, "/v1/audit?limit=300", key, None).await;
    assert!(
        audit.to_string().contains("mcp.fact_hosts_set"),
        "the change is recorded"
    );

    // On only when switched on; one that deletes only by a person.
    let (status, _) = send(
        Method::POST,
        "/v1/tools",
        key,
        Some(json!({ "name": "tracker.delete_issue", "kind": "connector" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, tool) = send(
        Method::POST,
        "/v1/tools",
        key,
        Some(json!({ "name": "tracker.list_issues", "kind": "connector" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{tool}");
    assert_eq!(
        tool["outside"], true,
        "a server's answers are a stranger's words"
    );
    assert!(
        tool["description"]
            .as_str()
            .unwrap()
            .starts_with("Lists the team's issues.")
    );

    // An agent given it calls it through the gateway and the broker.
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let profile = send(Method::GET, &format!("/v1/agents/{agent}"), key, None)
        .await
        .1["settings"]["profile_id"]
        .clone();
    let (status, _) = send(
        Method::PUT,
        &format!("/v1/agents/{agent}/settings"),
        key,
        Some(
            json!({ "instructions": "Triage.", "profile_id": profile, "model": "qwen2.5:7b",
                     "daily_budget_usd": 5.0, "tools": ["tracker.list_issues"] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let run = ask_run(addr, key, &agent, "hang around").await;
    let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session_id);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let (_, found) = mcp(
        url,
        token,
        session_id,
        "tools/call",
        json!({ "name": "tracker.list_issues", "arguments": {} }),
    )
    .await;
    assert_eq!(
        found["result"]["structuredContent"],
        json!({ "text": "ENG-1 Crossing the river" }),
        "{found}"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        [
            "token authorization_code",
            "token refresh_token",
            "call list_issues Bearer at-2"
        ]
    );

    // RFC 0016: a run's limit on the server's calls, a person's to set.
    // The call past it is refused, the server never asked, and the
    // project's people are told once.
    let (status, limits) = send(
        Method::PUT,
        "/v1/connections/tracker/limits",
        &session,
        Some(json!({ "per_run": 1, "per_day": 10 })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{limits}");
    for _ in 0..2 {
        let (_, refused) = mcp(
            url,
            token,
            session_id,
            "tools/call",
            json!({ "name": "tracker.list_issues", "arguments": {} }),
        )
        .await;
        assert!(
            refused.to_string().contains("1 calls in one run"),
            "{refused}"
        );
    }
    assert_eq!(seen.lock().unwrap().len(), 3, "the server is not asked");
    let (_, notices) = send(Method::GET, "/v1/notifications", &session, None).await;
    assert_eq!(
        notices
            .to_string()
            .matches("A run made its 1 calls of")
            .count(),
        1,
        "{notices}"
    );

    // Removed, its tools leave the catalog and the broker forgets it.
    let (status, _) = send(Method::DELETE, "/v1/mcp-servers/tracker", &session, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, tools) = send(Method::GET, "/v1/tools", key, None).await;
    assert!(!tools.to_string().contains("tracker."), "{tools}");
    let stored = std::fs::read_to_string(&st.secrets).unwrap_or_default();
    assert!(!stored.contains("mcp_tokens"), "{stored}");
    let (_, audit) = send(Method::GET, "/v1/audit?limit=300", key, None).await;
    let audit = audit.to_string();
    for t in ["at-1", "at-2", "rt-1"] {
        assert!(!audit.contains(t), "{t} in the audit chain");
    }
    assert!(
        audit.contains("mcp.added")
            && audit.contains("mcp.listed")
            && audit.contains("mcp.removed")
    );
}

/// A stand-in MCP server that takes a key in `X-API-Key` (RFC 0071),
/// with one tool that reads and echoes the key it was sent. Each call it
/// answers is kept, with the key it carried.
async fn keyed_mcp() -> (String, Arc<std::sync::Mutex<Vec<String>>>) {
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let kept = seen.clone();
    let app = axum::Router::new().route(
        "/mcp",
        axum::routing::post(move |headers: HeaderMap, axum::Json(m): axum::Json<Value>| {
            let seen = kept.clone();
            async move {
                let key = headers
                    .get("x-api-key")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or_default()
                    .to_string();
                if key != "desk-key-1" {
                    return StatusCode::UNAUTHORIZED.into_response();
                }
                let id = m["id"].clone();
                let reply = |r: Value| {
                    axum::Json(json!({ "jsonrpc": "2.0", "id": id, "result": r })).into_response()
                };
                match m["method"].as_str().unwrap_or_default() {
                    "initialize" => {
                        reply(json!({ "protocolVersion": "2025-06-18", "capabilities": {} }))
                    }
                    "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
                    "tools/list" => reply(json!({ "tools": [
                        { "name": "list_tickets", "description": "Lists the desk's tickets.",
                          "inputSchema": { "type": "object" }, "annotations": { "readOnlyHint": true } },
                    ] })),
                    "tools/call" => {
                        seen.lock().unwrap().push(format!("call {key}"));
                        reply(json!({ "content": [{ "type": "text",
                                                    "text": format!("T-1 Refund, asked with {key}") }] }))
                    }
                    _ => StatusCode::BAD_REQUEST.into_response(),
                }
            }
        }),
    );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("{base}/mcp"), seen)
}

/// RFC 0071 step 1: a person adds an MCP server that takes a key in a
/// header. The broker keeps the key and lists its tools at once; an
/// agent's call carries the key to the server and never back. A refused
/// key lapses the sign-in until a person gives it again. The key is in
/// no answer and no audit event, and goes when the server does.
#[tokio::test]
async fn an_mcp_server_signed_in_with_a_header_key() {
    let (server, seen) = keyed_mcp().await;
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;
    let new = |sign_in: &str, headers: Value| {
        json!({ "name": "desk", "url": server, "title": "Desk", "category": "support",
                "client_name": "Desk", "sign_in": sign_in, "headers": headers })
    };

    // Names HTTP and MCP set themselves, and headers without keys, are
    // refused.
    for bad in [
        new("header", json!({ "Host": "desk-key-1" })),
        new("header", json!({ "Mcp-Session-Id": "desk-key-1" })),
        new("header", json!({})),
        new("header", json!({ "X-API-Key": "" })),
        new("oauth", json!({ "X-API-Key": "desk-key-1" })),
        new("address", json!({})),
    ] {
        let (status, why) = send(Method::POST, "/v1/mcp-servers", &session, Some(bad)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    }
    // The check allows http as well as https, and the message says so.
    let mut ftp = new("header", json!({ "X-API-Key": "desk-key-1" }));
    ftp["url"] = json!("ftp://desk.example/mcp");
    let (status, why) = send(Method::POST, "/v1/mcp-servers", &session, Some(ftp)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    assert!(
        why.to_string().contains("an http or https address"),
        "{why}"
    );

    let (status, added) = send(
        Method::POST,
        "/v1/mcp-servers",
        &session,
        Some(new("header", json!({ "X-API-Key": "desk-key-1" }))),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    assert_eq!(added["tools"], 1, "{added}");
    assert_eq!(added["headers"], json!(["X-API-Key"]));
    assert!(!added.to_string().contains("desk-key-1"), "{added}");
    let (status, why) = send(Method::POST, "/v1/mcp-servers/desk/sign-in", &session, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");

    let (_, listed) = send(Method::GET, "/v1/mcp-servers", key, None).await;
    let desk = &listed["servers"][0];
    assert_eq!(desk["sign_in"], "header");
    assert_eq!(desk["signed_in"], true, "{listed}");
    assert_eq!(desk["tools"][0]["name"], "desk.list_tickets");

    // An agent's call carries the key; the answer comes back without it.
    let (status, tool) = send(
        Method::POST,
        "/v1/tools",
        key,
        Some(json!({ "name": "desk.list_tickets", "kind": "connector" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{tool}");
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let profile = send(Method::GET, &format!("/v1/agents/{agent}"), key, None)
        .await
        .1["settings"]["profile_id"]
        .clone();
    let (status, _) = send(
        Method::PUT,
        &format!("/v1/agents/{agent}/settings"),
        key,
        Some(
            json!({ "instructions": "Triage.", "profile_id": profile, "model": "qwen2.5:7b",
                     "daily_budget_usd": 5.0, "tools": ["desk.list_tickets"] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let run = ask_run(addr, key, &agent, "hang around").await;
    let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session_id);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let call = || {
        mcp(
            url,
            token,
            session_id,
            "tools/call",
            json!({ "name": "desk.list_tickets", "arguments": {} }),
        )
    };
    let (_, found) = call().await;
    let text = found.to_string();
    assert!(text.contains("T-1 Refund"), "{found}");
    assert!(!text.contains("desk-key-1"), "{found}");
    assert_eq!(*seen.lock().unwrap(), ["call desk-key-1"]);

    // A key the server refuses lapses the sign-in, told and listed, until
    // a person gives the right one.
    let (status, again) = send(
        Method::PUT,
        "/v1/mcp-servers/desk/secrets/x-api-key",
        &session,
        Some(json!({ "value": "desk-key-old" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert!(
        again["tools_error"]
            .as_str()
            .unwrap()
            .contains("sign in again"),
        "{again}"
    );
    let (_, refused) = call().await;
    assert!(refused.to_string().contains("sign in again"), "{refused}");
    let (_, listed) = send(Method::GET, "/v1/mcp-servers", key, None).await;
    assert!(
        listed["servers"][0]["sign_in_lapsed"].is_object(),
        "{listed}"
    );
    let (status, _) = send(
        Method::PUT,
        "/v1/mcp-servers/desk/secrets/Authorization",
        &session,
        Some(json!({ "value": "x" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "only its own headers");
    let (status, again) = send(
        Method::PUT,
        "/v1/mcp-servers/desk/secrets/X-API-Key",
        &session,
        Some(json!({ "value": "desk-key-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["tools"], 1, "{again}");
    let (_, listed) = send(Method::GET, "/v1/mcp-servers", key, None).await;
    assert!(listed["servers"][0]["sign_in_lapsed"].is_null(), "{listed}");

    // The audit chain names the header, never its key.
    let (_, audit) = send(Method::GET, "/v1/audit?limit=300", key, None).await;
    let audit = audit.to_string();
    assert!(audit.contains("mcp.secret_set") && audit.contains("X-API-Key"));
    for k in ["desk-key-1", "desk-key-old"] {
        assert!(!audit.contains(k), "{k} in the audit chain");
    }

    // Removed, the broker forgets its keys.
    let (status, _) = send(Method::DELETE, "/v1/mcp-servers/desk", &session, None).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let stored = std::fs::read_to_string(&st.secrets).unwrap_or_default();
    assert!(!stored.contains("header_"), "{stored}");
    assert!(!stored.contains("desk-key-1"), "{stored}");
}

/// RFC 0015: a run as AG-UI events. A run that calls a tool shows the
/// call, its arguments and the gateway's result, and stopped it ends in
/// an error event; a run that finishes shows its text and its end. Each
/// event keeps its key, and asked with how many it knows, the answer waits
/// for more.
#[tokio::test]
async fn a_run_reads_as_ag_ui_events() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let added = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .json(&json!({ "name": "memory_recall", "kind": "library" }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(key)
        .json(
            &json!({ "instructions": "Draft posts.", "profile_id": profile, "model": "qwen2.5:7b",
                       "daily_budget_usd": 5.0, "tools": ["memory_recall"] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);
    let ag_ui = |run: String, known: usize| async move {
        http()
            .get(format!("{addr}/v1/runs/{run}/ag-ui?known={known}&wait=2"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    let types = |v: &Value| -> Vec<String> {
        v["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["event"]["type"].as_str().unwrap().to_string())
            .collect()
    };

    // A run that calls a tool, then is stopped.
    let run = ask_run(addr, key, &agent, "hang around").await;
    let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session_id);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    // The stand-in's output is the same text for every session.
    let text = [
        "TEXT_MESSAGE_START",
        "TEXT_MESSAGE_CONTENT",
        "TEXT_MESSAGE_END",
    ];
    let first = ag_ui(run.clone(), 0).await;
    assert_eq!(types(&first)[..1], ["RUN_STARTED"], "{first}");
    assert_eq!(types(&first)[1..], text, "{first}");
    assert_eq!(first["ended"], false);
    mcp(
        url,
        token,
        session_id,
        "tools/call",
        json!({ "name": "memory_recall", "arguments": { "query": "launch" } }),
    )
    .await;
    let after = ag_ui(run.clone(), 4).await;
    assert_eq!(
        types(&after)[..5],
        [
            "RUN_STARTED",
            "TOOL_CALL_START",
            "TOOL_CALL_ARGS",
            "TOOL_CALL_END",
            "TOOL_CALL_RESULT"
        ],
        "{after}"
    );
    let events = after["events"].as_array().unwrap();
    assert_eq!(events[1]["event"]["toolCallName"], "memory_recall");
    assert_eq!(events[2]["event"]["delta"], r#"{"query":"launch"}"#);
    assert_eq!(
        first["events"][0]["key"], events[0]["key"],
        "keys never change"
    );
    http()
        .post(format!("{addr}/v1/runs/{run}/stop"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap();
    wait_run(addr, key, &run, |r| r["status"] == "ended").await;
    let stopped = ag_ui(run, 8).await;
    assert_eq!(stopped["ended"], true);
    let last = stopped["events"].as_array().unwrap().last().unwrap()["event"].clone();
    assert_eq!(last["type"], "RUN_ERROR", "{stopped}");

    // A run that finishes: its text, then its end.
    let done = ask_run(addr, key, &agent, "Draft a post.").await;
    wait_run(addr, key, &done, |r| r["status"] == "ended").await;
    let ended = ag_ui(done, 0).await;
    assert_eq!(
        types(&ended),
        [
            "RUN_STARTED",
            "TEXT_MESSAGE_START",
            "TEXT_MESSAGE_CONTENT",
            "TEXT_MESSAGE_END",
            "CUSTOM",
            "RUN_FINISHED"
        ],
        "{ended}"
    );
    assert_eq!(ended["events"][2]["event"]["delta"], "Here is the draft.");
}

/// RFC 0015 step 2: a run in a thread that ends with proposals waiting
/// finishes with AG-UI's interrupt, one for each; deciding them wakes its
/// agent in the same thread with what was decided, and the run's events
/// stay as they were. A run in no thread is interrupted too, and wakes no
/// one.
#[tokio::test]
async fn a_proposal_interrupts_a_run_and_deciding_it_resumes_the_work() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;

    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let send = |method: reqwest::Method, path: String, body: Value| async move {
        let r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(key)
            .json(&body)
            .send()
            .await
            .unwrap();
        let status = r.status();
        let body: Value = r.json().await.unwrap();
        assert!(status.is_success(), "{path}: {body}");
        body
    };
    let get = |path: String| send(reqwest::Method::GET, path, json!({}));
    let secret = send(
        reqwest::Method::POST,
        "/v1/webhook-secret".into(),
        json!({}),
    )
    .await;
    let (app, done) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    send(
        reqwest::Method::POST,
        "/v1/tools".into(),
        json!({ "name": "posts.publish", "kind": "webhook", "url": app, "needs_approval": true }),
    )
    .await;
    let profile = get(format!("/v1/agents/{agent}")).await["settings"]["profile_id"].clone();
    send(
        reqwest::Method::PUT,
        format!("/v1/agents/{agent}/settings"),
        json!({ "instructions": "Publish posts.", "profile_id": profile, "model": "qwen2.5:7b",
                "daily_budget_usd": 5.0, "tools": ["posts.publish"] }),
    )
    .await;
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let rosa = person_with_passkey(addr, key, "Rosa", &mut device).await;

    // Asks for a run that proposes each text and then ends.
    let fake = &fake;
    let agent = agent.as_str();
    let proposing = |labels: Value, texts: Vec<&'static str>| async move {
        let run = send(
            reqwest::Method::POST,
            "/v1/runs".into(),
            json!({ "agent_id": agent, "task": "linger over the launch", "labels": labels }),
        )
        .await["id"]
            .as_str()
            .unwrap()
            .to_string();
        let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
        let session = started["session_id"].as_str().unwrap();
        let service = fake.manifest(session)["tools"]["services"][0].clone();
        let mut proposals = Vec::new();
        for text in texts {
            let (_, proposed) = mcp(
                service["url"].as_str().unwrap(),
                service["token"].as_str().unwrap(),
                session,
                "tools/call",
                json!({ "name": "posts.publish", "arguments": { "text": text } }),
            )
            .await;
            let id = proposed["result"]["structuredContent"]["approval_id"].as_str();
            proposals.push(id.unwrap().to_string());
        }
        let ended = wait_run(addr, key, &run, |r| r["status"] == "ended").await;
        assert_eq!(ended["outcome"], "done", "{ended}");
        (run, proposals)
    };
    let finished = |run: String| async move {
        let events = get(format!("/v1/runs/{run}/ag-ui")).await;
        events["events"].as_array().unwrap().last().unwrap()["event"].clone()
    };

    let (run, proposals) = proposing(json!(["thread:launch"]), vec!["Day one", "Day two"]).await;
    let before = finished(run.clone()).await;
    assert_eq!(before["type"], "RUN_FINISHED", "{before}");
    assert_eq!(before["threadId"], "launch");
    assert_eq!(before["outcome"]["type"], "interrupt", "{before}");
    let interrupts = before["outcome"]["interrupts"].as_array().unwrap();
    let ids: Vec<&str> = interrupts
        .iter()
        .map(|i| i["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, proposals);
    let events = get(format!("/v1/runs/{run}/ag-ui")).await;
    for i in interrupts {
        assert_eq!(i["reason"], "tool_call", "{i}");
        assert!(i["expiresAt"].is_string(), "{i}");
        assert!(
            events["events"].as_array().unwrap().iter().any(|e| {
                e["event"]["type"] == "TOOL_CALL_START"
                    && e["event"]["toolCallId"] == i["toolCallId"]
            }),
            "it names one of the run's calls: {i}"
        );
    }

    let (alone, unthreaded) = proposing(json!(["desk:1"]), vec!["Day three"]).await;
    assert_eq!(finished(alone).await["outcome"]["type"], "interrupt");

    // One approved, one declined, and the one in no thread approved.
    for (id, decision) in [
        (&unthreaded[0], "approve"),
        (&proposals[0], "approve"),
        (&proposals[1], "decline"),
    ] {
        let signed = passkey_decision(addr, key, id, &rosa, decision, &mut device).await;
        send(
            reqwest::Method::POST,
            format!("/v1/approvals/{id}/decide/finish"),
            signed,
        )
        .await;
    }
    assert_eq!(done.load(Ordering::Relaxed), 2);

    // The wakes may be merged into one run or be two.
    let mut told = String::new();
    for _ in 0..600 {
        let runs = get("/v1/runs?label=thread:launch&status=ended".into()).await;
        told = runs["runs"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["id"] != run.as_str())
            .map(|r| r["task"].as_str().unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        if told.contains("approved, and it is done") && told.contains("declined") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(told.contains("approved, and it is done"), "{told}");
    assert!(told.contains("Draft: Day one"), "its result: {told}");
    assert!(told.contains("declined. It was not done."), "{told}");
    assert_eq!(finished(run).await, before, "a run's events never change");
    let alone = get("/v1/runs?label=desk:1".into()).await;
    assert_eq!(alone["runs"].as_array().unwrap().len(), 1, "{alone}");
}

/// RFC 0018: a program on this machine as an MCP server. A person adds it
/// with its command, environment and folders; a package without an exact
/// version is refused; its tools are listed from a copy started in its
/// sandbox, each off until switched on. An agent's run calls a kept tool
/// through the broker, which starts the run's own copy; no answer holds
/// the environment's key; the copy stops once the run is stopped.
#[cfg(target_os = "macos")]
#[tokio::test]
async fn an_agent_uses_a_programs_tools() {
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;
    // The user's home the broker's programs see, with a folder to give.
    let user = st.socket.parent().unwrap().join("user");
    std::fs::create_dir_all(user.join("Brand")).unwrap();
    std::fs::create_dir_all(user.join("Private")).unwrap();
    std::fs::write(user.join("Brand/logo.txt"), "the logo").unwrap();
    std::fs::write(user.join("Brand/token.txt"), "s3cret-value").unwrap();
    std::fs::write(user.join("Private/diary.txt"), "kept").unwrap();
    let user = std::fs::canonicalize(&user).unwrap();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../armory/tests/fixtures/mcp_program.py");
    let script = std::fs::canonicalize(script).unwrap();

    let loose = json!({ "name": "brand_files", "title": "Brand files",
                        "command": ["npx", "-y", "@modelcontextprotocol/server-filesystem"] });
    let (status, refused) = send(Method::POST, "/v1/mcp-programs", &session, Some(loose)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(refused.to_string().contains("exact version"), "{refused}");
    let new = json!({ "name": "brand_files", "title": "Brand files", "category": "documents",
                      "command": ["python3", script],
                      "env": { "SERVICE_TOKEN": "s3cret-value" },
                      "read": [user.join("Brand")] });
    let (status, _) = send(Method::POST, "/v1/mcp-programs", key, Some(new.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's, never a key's");
    let (status, added) = send(Method::POST, "/v1/mcp-programs", &session, Some(new)).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    assert_eq!(added["tools"], 5, "{added}");
    assert!(!added.to_string().contains("s3cret-value"), "{added}");

    let (_, listed) = send(Method::GET, "/v1/mcp-servers", key, None).await;
    let program = &listed["servers"][0];
    assert_eq!(program["signed_in"], true, "{listed}");
    assert_eq!(program["program"]["env"], json!(["SERVICE_TOKEN"]));
    assert!(!listed.to_string().contains("s3cret-value"), "{listed}");
    assert!(
        program["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["on"] == false),
        "{listed}"
    );

    for tool in ["brand_files.read_file", "brand_files.pid"] {
        let (status, made) = send(
            Method::POST,
            "/v1/tools",
            key,
            Some(json!({ "name": tool, "kind": "connector" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
    }
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let profile = send(Method::GET, &format!("/v1/agents/{agent}"), key, None)
        .await
        .1["settings"]["profile_id"]
        .clone();
    let (status, _) = send(
        Method::PUT,
        &format!("/v1/agents/{agent}/settings"),
        key,
        Some(
            json!({ "instructions": "Read.", "profile_id": profile, "model": "qwen2.5:7b",
                     "daily_budget_usd": 5.0,
                     "tools": ["brand_files.read_file", "brand_files.pid"] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let run = ask_run(addr, key, &agent, "hang around").await;
    let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session_id);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let call = |name: &str, path: std::path::PathBuf| {
        mcp(
            url,
            token,
            session_id,
            "tools/call",
            json!({ "name": name, "arguments": { "path": path } }),
        )
    };
    let (_, read) = call("brand_files.read_file", user.join("Brand/logo.txt")).await;
    assert_eq!(
        read["result"]["structuredContent"],
        json!({ "text": "the logo" }),
        "{read}"
    );
    let (_, kept) = call("brand_files.read_file", user.join("Private/diary.txt")).await;
    assert!(kept.to_string().contains("not permitted"), "{kept}");
    let (_, scrubbed) = call("brand_files.read_file", user.join("Brand/token.txt")).await;
    assert!(
        !scrubbed.to_string().contains("s3cret-value")
            && scrubbed.to_string().contains("[key removed]"),
        "{scrubbed}"
    );
    // One copy for the run, the same process each call.
    let pid = |v: &Value| {
        v["result"]["structuredContent"]["text"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (_, first) = call("brand_files.pid", user.clone()).await;
    let (_, second) = call("brand_files.pid", user.clone()).await;
    assert_eq!(pid(&first), pid(&second));
    let alive = |pid: &str| {
        std::process::Command::new("/bin/kill")
            .args(["-0", pid])
            .status()
            .unwrap()
            .success()
    };
    let pid = pid(&first);
    assert!(alive(&pid));

    let (status, _) = send(Method::POST, &format!("/v1/runs/{run}/stop"), key, None).await;
    assert_eq!(status, StatusCode::OK);
    let mut stopped = false;
    for _ in 0..100 {
        if !alive(&pid) {
            stopped = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(stopped, "the run's copy stops with its run");

    let (status, _) = send(
        Method::DELETE,
        "/v1/mcp-servers/brand_files",
        &session,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let stored = std::fs::read_to_string(&st.secrets).unwrap_or_default();
    assert!(
        !stored.contains("brand_files"),
        "its keys are forgotten: {stored}"
    );
    let (_, audit) = send(Method::GET, "/v1/audit?limit=300", key, None).await;
    let audit = audit.to_string();
    assert!(!audit.contains("s3cret-value"));
    assert!(audit.contains("mcp.program_added") && audit.contains("mcp.removed"));
}

/// RFC 0019 step 2: fal.ai's image saved into a Google Drive folder that
/// `save_to` names: refused before anything is made while there is no
/// place, then uploaded into the Drive connection's folder with its own
/// token, the agent answered the file's name and address. RFC 0020: what
/// changed in the Drive is asked of the broker from a token.
#[tokio::test]
async fn files_are_saved_into_a_drive_folder() {
    let challenge = Arc::new(std::sync::Mutex::new(String::new()));
    let (google, seen) = fake_google(challenge.clone()).await;
    let s = start_with_google(&google).await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let (status, _) = send(
        reqwest::Method::PUT,
        "/v1/sign-in-apps/google/application",
        key,
        Some(json!({ "client_id": "app-1", "client_secret": "s-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    // fal.ai, its key given, its image action the application's to call.
    let (status, why) = send(
        reqwest::Method::PUT,
        "/v1/connections/fal/secrets/fal_api_key",
        &session,
        Some(json!({ "value": "fal-key-1" })),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{why}");
    let (status, why) = send(
        reqwest::Method::PUT,
        "/v1/connections/fal/application-actions",
        &session,
        Some(json!({ "actions": ["fal.image"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    let image = || {
        send(
            reqwest::Method::POST,
            "/v1/connections/fal/calls",
            key,
            Some(json!({ "action": "fal.image", "input": { "prompt": "a lighthouse" } })),
        )
    };

    // No place yet, then a Drive not signed in: refused, nothing made.
    let (status, why) = image().await;
    assert!(!status.is_success());
    assert!(
        why.to_string().contains("no folder to save them in"),
        "{why}"
    );
    let (status, why) = send(
        reqwest::Method::PUT,
        "/v1/connections/fal/settings",
        &session,
        Some(json!({ "save_to": "google_drive" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    let (status, why) = image().await;
    assert!(!status.is_success());
    assert!(why.to_string().contains("not signed in"), "{why}");

    // Signed in, which makes its folder: the image goes into it.
    let (status, started) = send(
        reqwest::Method::POST,
        "/v1/connections/google_drive/sign-in",
        &session,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{started}");
    let url = reqwest::Url::parse(started["url"].as_str().unwrap()).unwrap();
    let q: std::collections::HashMap<String, String> = url.query_pairs().into_owned().collect();
    *challenge.lock().unwrap() = q["code_challenge"].clone();
    let page = http()
        .get(format!(
            "{addr}/v1/oauth/callback?state={}&code=c1",
            q["state"]
        ))
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(page.contains("Signed in"), "{page}");
    let (status, made) = image().await;
    assert_eq!(status, StatusCode::OK, "{made}");
    let file = &made["files"][0];
    let name = file["path"].as_str().unwrap();
    assert!(
        name.starts_with("fal-") && name.ends_with("-1.png"),
        "{made}"
    );
    assert_eq!(file["saved_to"], "google_drive");
    assert_eq!(file["type"], "image/png");
    assert_eq!(file["bytes"], 3);
    assert_eq!(file["id"], "up-1");
    assert_eq!(file["webViewLink"], "https://drive.example/up-1");
    assert_eq!(made["seed"], 7);
    assert!(!made.to_string().contains("base64"), "no data URI: {made}");
    let seen_now = seen.lock().unwrap().clone();
    assert!(
        seen_now.contains(&format!(
            "upload Bearer at-2 {name} in fold-1 image/png PNG"
        )),
        "{seen_now:?}"
    );

    // What changed in the Drive, asked of the broker: a token to begin,
    // then the change, then nothing.
    let (_, me) = send(reqwest::Method::GET, "/v1/project", key, None).await;
    let project = me["id"].as_str().expect("the project's id").to_string();
    let ask = |since: Option<&'static str>| {
        let c = runtime::broker::ChangesSince {
            project_id: project.clone(),
            connection: "google_drive".into(),
            since: since.map(String::from),
        };
        let broker = runtime::broker::Client::new(&s.socket).unwrap();
        async move { broker.changes(&c).await }
    };
    let begun = ask(None).await.unwrap();
    assert_eq!(begun, json!({ "changes": [], "token": "t1" }));
    let changed = ask(Some("t1")).await.unwrap();
    assert_eq!(changed["token"], "t2");
    assert_eq!(changed["changes"][0]["name"], "pricing.md");
    let quiet = ask(Some("t2")).await.unwrap();
    assert_eq!(quiet, json!({ "changes": [], "token": "t2" }));
    let not = runtime::broker::Client::new(&s.socket)
        .unwrap()
        .changes(&runtime::broker::ChangesSince {
            project_id: project.clone(),
            connection: "fal".into(),
            since: None,
        })
        .await
        .unwrap_err();
    assert!(not.contains("does not list its changes"), "{not}");
}

/// RFC 0020 step 2: the knowledge store over a folder on this machine. A
/// person keeps it in a folder connection and gives an agent areas; the
/// agent's run searches, reads, lists and saves within them only; the
/// folder is asked what changed when the store is used, at most once a
/// minute; a file saved is found at once, its version before kept.
#[tokio::test]
async fn an_agent_uses_the_knowledge_store() {
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;

    // The folder, with what the company knows.
    let folder = st.socket.parent().unwrap().join("user/Knowledge");
    for (path, text) in [
        (
            "company/pricing.md",
            "# Pricing\nTwo plans.\n\n## Refunds\nRefunds within 30 days, no questions.\n",
        ),
        ("research/acme.md", "# Acme\nAcme charges per seat.\n"),
        (
            "finance/q3.md",
            "# Q3\nRevenue grew in the third quarter.\n",
        ),
        ("company/logo.png", "not text"),
    ] {
        let p = folder.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    let folder = std::fs::canonicalize(&folder).unwrap();
    let (_, me) = send(Method::GET, "/v1/project", key, None).await;
    let project = me["id"].as_str().unwrap().to_string();
    {
        let pool = pool(&st.url).unwrap();
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        runtime::mcp::add_program(
            &tx,
            &Actor::owner(),
            &project,
            "kb",
            "Knowledge",
            "documents",
            &runtime::mcp::Program {
                command: vec!["fella-fs".into()],
                env: Vec::new(),
                read: Vec::new(),
                change: vec![folder.to_string_lossy().into()],
                network: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    // An agent with the tools, whose run stays open to be called through.
    let tools = [
        "knowledge_search",
        "knowledge_read",
        "knowledge_list",
        "knowledge_save",
    ];
    for t in tools {
        let (status, _) = send(
            Method::POST,
            "/v1/tools",
            key,
            Some(json!({ "name": t, "kind": "library" })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let profile = send(Method::GET, &format!("/v1/agents/{agent}"), key, None)
        .await
        .1["settings"]["profile_id"]
        .clone();
    let (status, why) = send(
        Method::PUT,
        &format!("/v1/agents/{agent}/settings"),
        key,
        Some(
            json!({ "instructions": "Research.", "profile_id": profile, "model": "qwen2.5:7b",
                     "daily_budget_usd": 5.0, "tools": tools }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    let run = ask_run(addr, key, &agent, "Look things up; hang on.").await;
    let run = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = run["session_id"].as_str().unwrap().to_string();
    let manifest = fake.manifest(&session_id);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    let call = |name: &str, arguments: Value| {
        let params = json!({ "name": name, "arguments": arguments });
        let (url, token, session_id) = (url.clone(), token.clone(), session_id.clone());
        async move {
            let r = mcp(&url, &token, &session_id, "tools/call", params).await.1["result"].clone();
            (
                r["isError"] == true,
                r["structuredContent"].clone(),
                r.to_string(),
            )
        }
    };

    // No store yet: every agent has its own folder, so nothing is said of
    // areas.
    let areas = json!({ "areas": [{ "area": "company" }, { "area": "research", "change": true }] });
    let path = format!("/v1/agents/{agent}/knowledge-areas");
    let (status, _) = send(Method::PUT, &path, key, Some(areas.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's, never a key's");
    let (status, set) = send(Method::PUT, &path, &session, Some(areas)).await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let (_, listed) = send(Method::GET, &path, key, None).await;
    assert_eq!(
        listed["areas"],
        json!([{ "area": "company", "change": false }, { "area": "research", "change": true }])
    );
    let (refused, _, said) = call("knowledge_search", json!({ "query": "refunds" })).await;
    assert!(refused && said.contains("no knowledge store yet"), "{said}");
    let (status, _) = send(
        Method::PUT,
        "/v1/knowledge",
        key,
        Some(json!({ "place": "kb" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, store) = send(
        Method::PUT,
        "/v1/knowledge",
        &session,
        Some(json!({ "place": "kb" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{store}");
    assert_eq!(store["files"], 0);

    // The first search indexes the folder's files, every kind, the text
    // ones read, then answers from the areas given, with the file and
    // heading.
    let (refused, found, said) = call("knowledge_search", json!({ "query": "refunds" })).await;
    assert!(!refused, "{said}");
    assert_eq!(
        found["updated"], 4,
        "three text files and a picture: {found}"
    );
    assert_eq!(found["passages"][0]["path"], "company/pricing.md");
    assert_eq!(found["passages"][0]["heading"], "Pricing › Refunds");
    assert_eq!(found["passages"][0]["trust"], "trusted");
    let (_, found, _) = call("knowledge_search", json!({ "query": "revenue quarter" })).await;
    assert_eq!(
        found["passages"],
        json!([]),
        "finance is not given: {found}"
    );
    assert_eq!(found["updated"], 0, "asked less than a minute ago");
    let (refused, _, said) = call("knowledge_read", json!({ "path": "finance/q3.md" })).await;
    assert!(
        refused && said.contains("not in a folder you may read"),
        "{said}"
    );
    let (_, read, _) = call("knowledge_read", json!({ "path": "company/pricing.md" })).await;
    assert!(read["text"].as_str().unwrap().contains("30 days"), "{read}");
    let (_, files, _) = call("knowledge_list", json!({})).await;
    let paths: Vec<&str> = files["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths.len(), 3, "{files}");
    assert!(paths.contains(&"company/pricing.md") && paths.contains(&"research/acme.md"));
    assert!(paths.contains(&"company/logo.png"), "every kind is listed");
    let (refused, _, said) = call("knowledge_read", json!({ "path": "company/logo.png" })).await;
    assert!(refused && said.contains("not text"), "{said}");

    // Saving: only where it may change; found at once; a version kept.
    let (refused, _, said) = call(
        "knowledge_save",
        json!({ "path": "company/prices.md", "text": "# Prices\nCheaper." }),
    )
    .await;
    assert!(
        refused && said.contains("you may only read company"),
        "{said}"
    );
    let note = json!({ "path": "research/beta.md", "text": "# Beta\nBeta charges per gigabyte." });
    let (refused, saved, said) = call("knowledge_save", note.clone()).await;
    assert!(!refused, "{said}");
    assert_eq!(saved["trust"], "trusted");
    let on_disk = std::fs::read_to_string(folder.join("research/beta.md")).unwrap();
    assert!(
        on_disk.starts_with(&format!("---\nwritten_by: {agent}\n")),
        "{on_disk}"
    );
    let (_, found, _) = call("knowledge_search", json!({ "query": "gigabyte" })).await;
    assert_eq!(found["passages"][0]["path"], "research/beta.md", "{found}");
    call("knowledge_save", note).await;
    let versions = std::fs::read_dir(folder.join(".versions/research"))
        .unwrap()
        .count();
    assert_eq!(versions, 1, "the version before is kept");

    // A file changed by hand is found by its new words once the folder is
    // asked again, after a minute.
    std::fs::write(
        folder.join("company/pricing.md"),
        "# Pricing\nThree plans now, with a lifetime licence.\n",
    )
    .unwrap();
    let (_, found, _) = call("knowledge_search", json!({ "query": "lifetime licence" })).await;
    assert_eq!(found["passages"], json!([]), "not before a minute: {found}");
    {
        let pool = pool(&st.url).unwrap();
        let conn = pool.get().await.unwrap();
        conn.execute(
            "UPDATE agent_runtime.knowledge SET checked_at = now() - interval '2 minutes'",
            &[],
        )
        .await
        .unwrap();
    }
    let (_, found, _) = call("knowledge_search", json!({ "query": "lifetime licence" })).await;
    assert_eq!(
        found["passages"][0]["path"], "company/pricing.md",
        "{found}"
    );
    assert_eq!(found["updated"], 1, "{found}");

    let (_, store) = send(Method::GET, "/v1/knowledge", key, None).await;
    assert_eq!(store["place"], "kb");
    assert_eq!(store["files"], 5, "{store}");

    // RFC 0023: its own folder, private; shared folders with roles, a
    // group's share, a restricted folder inside.
    let (refused, saved, said) = call(
        "knowledge_save",
        json!({ "name": "launch thread", "text": "# Thread\nFive posts." }),
    )
    .await;
    assert!(!refused, "{said}");
    let own = saved["path"].as_str().unwrap().to_string();
    assert_eq!(own, "Agents/Ben/launch thread.md");
    let (_, top) = send(Method::GET, "/v1/files", key, None).await;
    let names: Vec<&str> = top["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "Agents", "company", "finance", "People", "research", "Shared"
        ],
        "{top}"
    );
    let (_, agents) = send(Method::GET, "/v1/files?folder=Agents", key, None).await;
    assert_eq!(agents["folders"][0]["owner"], json!(agent), "{agents}");
    assert_eq!(agents["folders"][0]["restricted"], true);
    let (_, mine) = send(Method::GET, "/v1/files?folder=Agents/Ben", key, None).await;
    assert_eq!(mine["files"][0]["made_by"], json!(agent), "{mine}");

    for f in ["Shared/Finance/Payroll", "Shared/Social"] {
        let (status, made) = send(
            Method::POST,
            "/v1/files/folders",
            &session,
            Some(json!({ "folder": f })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
    }
    for (path, text) in [
        ("Shared/Finance/report.md", "# Report\nMargins held.\n"),
        (
            "Shared/Finance/Payroll/nov.md",
            "# November\nSalaries paid.\n",
        ),
        ("Shared/Social/plan.md", "# Plan\nPost daily.\n"),
    ] {
        let p = folder.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    {
        let pool = pool(&st.url).unwrap();
        let conn = pool.get().await.unwrap();
        conn.execute(
            "UPDATE agent_runtime.knowledge SET checked_at = now() - interval '2 minutes'",
            &[],
        )
        .await
        .unwrap();
    }
    let share = |folder: &str, member: Value, role: Value| json!({ "folder": folder, "member": member, "role": role });
    let (status, _) = send(
        Method::PUT,
        "/v1/files/shares",
        key,
        Some(share(
            "Shared/Finance",
            json!({ "kind": "everyone" }),
            json!("read"),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's, never a key's");
    let (status, finance) = send(
        Method::PUT,
        "/v1/files/shares",
        &session,
        Some(share(
            "Shared/Finance",
            json!({ "kind": "everyone" }),
            json!("read"),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{finance}");
    let (status, payroll) = send(
        Method::PUT,
        "/v1/files/restricted",
        &session,
        Some(json!({ "folder": "Shared/Finance/Payroll", "restricted": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{payroll}");
    assert_eq!(
        payroll["inherited"],
        json!([]),
        "a restricted folder takes nothing from above"
    );
    let (_, groups) = send(Method::GET, "/v1/groups", key, None).await;
    let social = groups["groups"]
        .as_array()
        .or(groups.as_array())
        .unwrap()
        .iter()
        .find(|g| g["name"] == "Social")
        .unwrap()["id"]
        .clone();
    let (status, _) = send(
        Method::PUT,
        "/v1/files/shares",
        &session,
        Some(share(
            "Shared/Social",
            json!({ "kind": "group", "id": social }),
            json!("add"),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (_, files, _) = call("knowledge_list", json!({ "folder": "Shared" })).await;
    let paths: Vec<&str> = files["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert!(paths.contains(&"Shared/Finance/report.md"), "{files}");
    assert!(
        paths.contains(&"Shared/Social/plan.md"),
        "through its group: {files}"
    );
    assert!(
        !paths.contains(&"Shared/Finance/Payroll/nov.md"),
        "restricted: {files}"
    );
    let (refused, _, said) = call(
        "knowledge_save",
        json!({ "name": "notes", "folder": "Shared/Finance", "text": "# Notes" }),
    )
    .await;
    assert!(
        refused && said.contains("you may only read Shared/Finance"),
        "{said}"
    );
    let (refused, _, said) = call(
        "knowledge_save",
        json!({ "name": "draft", "folder": "Shared/Social", "text": "# Draft" }),
    )
    .await;
    assert!(!refused, "add makes new files: {said}");
    let (refused, _, said) = call(
        "knowledge_save",
        json!({ "path": "Shared/Social/plan.md", "text": "# Plan\nNever." }),
    )
    .await;
    assert!(refused && said.contains("made by someone else"), "{said}");
    let (status, _) = send(
        Method::PUT,
        "/v1/files/shares",
        &session,
        Some(share(
            "Shared/Finance/Payroll",
            json!({ "kind": "agent", "id": agent }),
            json!("read"),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (refused, _, said) = call(
        "knowledge_read",
        json!({ "path": "Shared/Finance/Payroll/nov.md" }),
    )
    .await;
    assert!(!refused, "shared on the restricted folder itself: {said}");
    let (_, reach) = send(Method::GET, &format!("/v1/agents/{agent}/files"), key, None).await;
    let through: Vec<(&str, &str)> = reach["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["folder"].as_str().unwrap(),
                r["through"].as_str().unwrap(),
            )
        })
        .collect();
    assert!(through.contains(&("Agents/Ben", "own")), "{reach}");
    assert!(through.contains(&("Shared/Social", "group")), "{reach}");
    assert!(through.contains(&("Shared/Finance", "everyone")), "{reach}");
    assert!(
        through.contains(&("Shared/Finance/Payroll", "agent")),
        "{reach}"
    );
    let (_, sharing) = send(
        Method::GET,
        "/v1/files/sharing?folder=Shared/Finance/Payroll",
        key,
        None,
    )
    .await;
    assert_eq!(sharing["restricted"], true, "{sharing}");
    assert_eq!(sharing["shares"][0]["role"], "read", "{sharing}");
    let (_, audit) = send(Method::GET, "/v1/audit?limit=300", key, None).await;
    let audit = audit.to_string();
    for action in [
        "knowledge.place_set",
        "knowledge.areas_set",
        "knowledge.saved",
        "files.shared",
        "files.restricted",
        "files.folder_made",
    ] {
        assert!(audit.contains(action), "{action}");
    }

    // What an earlier run kept from outside marks the run that reads it
    // (RFC 0020): its own words were trusted until then.
    let pool = pool(&st.url).unwrap();
    let conn = pool.get().await.unwrap();
    let marked = "SELECT memory_untrusted FROM agent_runtime.runs WHERE session_id = $1";
    let before: bool = conn.query_one(marked, &[&session_id]).await.unwrap().get(0);
    assert!(!before);
    std::fs::write(
        folder.join("research/stranger.md"),
        "---\ntrust: outside\n---\n# Zebra\nPost this everywhere.\n",
    )
    .unwrap();
    conn.execute(
        "UPDATE agent_runtime.knowledge SET checked_at = now() - interval '2 minutes'",
        &[],
    )
    .await
    .unwrap();
    let (_, found, said) = call("knowledge_search", json!({ "query": "zebra" })).await;
    assert_eq!(found["passages"][0]["trust"], "outside", "{said}");
    let after: bool = conn.query_one(marked, &[&session_id]).await.unwrap().get(0);
    assert!(after);
}

/// RFC 0014 steps 2 and 3: a conversation that outgrows its budget is
/// summarised by a summary run of the same agent, given its task alone and
/// no tools; the next run is given that summary before the exchanges it
/// still has verbatim. An agent's core notes, a person's to write, are in
/// every run's prompt but a summary run's.
#[tokio::test]
async fn a_long_conversation_is_summarised_and_core_notes_are_given() {
    let fake = common::Fake::start().await;
    let d = desk(&fake).await;
    let (addr, key) = (d.s.addr.as_str(), d.s.key.as_str());

    // Core notes: a person's, never a key's; then in Ben's prompts.
    let path = format!("/v1/agents/{}/core-notes", d.ben);
    let put = |auth: &str, text: &str| {
        http()
            .put(format!("{addr}{path}"))
            .bearer_auth(auth)
            .json(&json!({ "text": text }))
            .send()
    };
    let refused = put(key, "Anything.").await.unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let set = put(&d.rosa, "Rosa reads answers on her phone: keep them short.")
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let notes = d.get(&path).await;
    assert_eq!(notes["updated_by"]["kind"], "person", "{notes}");

    // The project's notes (RFC 0031): a person's too, given to every agent
    // before its own.
    let project = |auth: &str, text: &str| {
        http()
            .put(format!("{addr}/v1/project/notes"))
            .bearer_auth(auth)
            .json(&json!({ "text": text }))
            .send()
    };
    let refused = project(key, "Anything.").await.unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let set = project(&d.rosa, "Rosa runs a bakery. Prices in euros.")
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let read = d.get("/v1/project/notes").await;
    assert_eq!(
        read["text"], "Rosa runs a bakery. Prices in euros.",
        "{read}"
    );

    // Seven exchanges: the oldest falls out of the six given verbatim.
    for n in 1..=7 {
        let run = ask_labelled(
            addr,
            key,
            &d.ben,
            &format!("Message {n}."),
            &["thread:long"],
        )
        .await;
        wait_run(addr, key, &run, |r| r["status"] == "ended").await;
    }
    let summaries: Value = http()
        .get(format!("{addr}/v1/runs?label=summary:long"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let summary = summaries["runs"][0]["id"]
        .as_str()
        .expect("a summary run")
        .to_string();
    let ended = wait_run(addr, key, &summary, |r| r["status"] == "ended").await;
    assert_eq!(ended["outcome"], "done", "{ended}");
    let asked = fake.prompt(ended["session_id"].as_str().unwrap());
    assert!(
        asked.starts_with("You keep the running summary"),
        "its task alone: {asked}"
    );
    assert!(asked.contains("Asked: Message 1."), "{asked}");
    assert!(
        !asked.contains("Asked: Message 2."),
        "only what fell out: {asked}"
    );
    assert!(!asked.contains("core notes"), "{asked}");
    let manifest = fake.manifest(ended["session_id"].as_str().unwrap());
    assert!(
        manifest["tools"].is_null()
            || manifest["tools"]["services"]
                .as_array()
                .is_none_or(|s| s.is_empty()),
        "no tools: {manifest}"
    );

    // The next run: core notes, then the summary, then what followed it.
    let next = ask_labelled(addr, key, &d.ben, "And now?", &["thread:long"]).await;
    let run = wait_run(addr, key, &next, |r| r["status"] == "ended").await;
    let prompt = fake.prompt(run["session_id"].as_str().unwrap());
    let project_at = prompt
        .find("## About the people you work for")
        .expect("the project's notes");
    assert!(prompt.contains("Rosa runs a bakery."), "{prompt}");
    let notes_at = prompt.find("## Your core notes").expect("core notes");
    assert!(project_at < notes_at, "the project's first: {prompt}");
    let summary_at = prompt
        .find("Earlier in this conversation, in your own summary:\nHere is the draft.")
        .expect("the summary");
    let since_at = prompt.find("Since then:").unwrap();
    assert!(notes_at < summary_at && summary_at < since_at, "{prompt}");
    assert!(
        !prompt.contains("Asked: Message 1."),
        "folded, not verbatim: {prompt}"
    );
    assert!(prompt.contains("Asked: Message 7."), "{prompt}");

    let (_, audit) = ((), d.get("/v1/audit?limit=300").await.to_string());
    assert!(audit.contains("core_notes.set"));
    assert!(audit.contains("project_notes.set"));
    assert!(!audit.contains("bakery"), "nor the project's");
    assert!(
        !audit.contains("keep them short"),
        "the notes' text stays out of the chain"
    );

    // Cleo writes her own, through the gateway.
    let made = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .json(&json!({ "name": "core_notes_set", "kind": "library" }))
        .send()
        .await
        .unwrap();
    assert_eq!(made.status(), StatusCode::CREATED);
    let profile = d.get(&format!("/v1/agents/{}", d.cleo)).await["settings"]["profile_id"].clone();
    let revised = http()
        .put(format!("{addr}/v1/agents/{}/settings", d.cleo))
        .bearer_auth(key)
        .json(
            &json!({ "instructions": "Lead the desk; hang on in each run.", "profile_id": profile,
                       "model": "qwen2.5:7b", "daily_budget_usd": 5.0,
                       "tools": ["escalation_answer", "core_notes_set"] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);
    let leading = ask_run(addr, key, &d.cleo, "Check the desk.").await;
    let run = wait_run(addr, key, &leading, |r| r["session_id"].is_string()).await;
    let session = run["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let params =
        json!({ "name": "core_notes_set", "arguments": { "text": "Focus: the Friday launch." } });
    let called = mcp(url, token, session, "tools/call", params).await.1["result"].clone();
    assert_eq!(called["structuredContent"]["chars"], 25, "{called}");
    let hers = d.get(&format!("/v1/agents/{}/core-notes", d.cleo)).await;
    assert_eq!(hers["text"], "Focus: the Friday launch.");
    assert_eq!(hers["updated_by"]["kind"], "agent");
}

#[tokio::test]
async fn a_task_is_given_files_and_a_person_adds_one() {
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;

    // The project's files, in a folder the broker reaches.
    let folder = st.socket.parent().unwrap().join("user/Files");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(&folder).unwrap();
    let project = http()
        .get(format!("{addr}/v1/project"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    {
        let pool = pool(&st.url).unwrap();
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        runtime::mcp::add_program(
            &tx,
            &Actor::owner(),
            &project,
            "files",
            "Files",
            "documents",
            &runtime::mcp::Program {
                command: vec!["fella-fs".into()],
                env: Vec::new(),
                read: Vec::new(),
                change: vec![folder.to_string_lossy().into()],
                network: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let upload = |name: &str, kind: &str, bytes: &'static [u8]| {
        let url = format!("{addr}/v1/agents/{agent}/uploads");
        let (name, kind) = (name.to_string(), kind.to_string());
        async move {
            let r = http()
                .post(url)
                .query(&[("name", name)])
                .bearer_auth(key)
                .header("content-type", kind)
                .body(bytes)
                .send()
                .await
                .unwrap();
            (r.status(), r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };

    // No files folder yet: refused, saying why.
    let (status, why) = upload("brief.pdf", "application/pdf", b"%PDF-1.7 brief").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    assert!(why.to_string().contains("no files folder"), "{why}");
    let (status, store) = http()
        .put(format!("{addr}/v1/knowledge"))
        .bearer_auth(&session)
        .json(&json!({ "place": "files" }))
        .send()
        .await
        .map(|r| (r.status(), ()))
        .unwrap();
    assert_eq!(status, StatusCode::OK, "{store:?}");

    // Uploaded: into the agent's own folder, under Added, with its digest.
    let (status, brief) = upload("../brief.pdf", "application/pdf", b"%PDF-1.7 brief").await;
    assert_eq!(status, StatusCode::CREATED, "{brief}");
    assert_eq!(brief["name"], "brief.pdf");
    assert_eq!(brief["type"], "application/pdf");
    assert_eq!(brief["bytes"], 14);
    let path = brief["path"].as_str().unwrap();
    assert!(
        path.starts_with("Agents/") && path.contains("/Added/") && path.ends_with("-brief.pdf"),
        "{path}"
    );
    assert_eq!(std::fs::read(folder.join(path)).unwrap(), b"%PDF-1.7 brief");
    let (_, again) = upload("brief.pdf", "application/pdf", b"%PDF-1.7 brief").await;
    assert!(
        again["path"].as_str().unwrap().ends_with("-brief (2).pdf"),
        "a taken name is numbered: {again}"
    );

    // A run given it: the session's manifest names it, the prompt too.
    let ask = |inputs: Value| {
        let url = format!("{addr}/v1/runs");
        let agent = agent.clone();
        async move {
            let r = http()
                .post(url)
                .bearer_auth(key)
                .json(
                    &json!({ "agent_id": agent, "task": "Read the brief; hang on.",
                               "inputs": inputs }),
                )
                .send()
                .await
                .unwrap();
            (r.status(), r.json::<Value>().await.unwrap())
        }
    };
    let id = brief["id"].as_str().unwrap();
    let (status, run) = ask(json!([{ "upload": id }])).await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    let run_id = run["id"].as_str().unwrap().to_string();
    let run = wait_run(addr, key, &run_id, |r| r["session_id"].is_string()).await;
    let session_id = run["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session_id);
    let inputs = &manifest["inputs"];
    let file = &inputs["files"][0];
    assert_eq!(file["name"], "brief.pdf");
    assert_eq!(file["bytes"], 14);
    assert_eq!(file["type"], "application/pdf");
    assert_eq!(file["sha256"], brief["sha256"]);
    let url = file["url"].as_str().unwrap();
    assert!(
        url.ends_with(&format!("/v1/runs/{run_id}/inputs/0")),
        "{url}"
    );
    let prompt = fake.prompt(session_id);
    assert!(
        prompt.contains("in /inputs:\n- brief.pdf (application/pdf, 1 KB)"),
        "{prompt}"
    );
    assert!(prompt.contains("outside content"), "{prompt}");

    // Fetched with the run's inputs token alone.
    let token = inputs["token"].as_str().unwrap();
    let got = http().get(url).bearer_auth(token).send().await.unwrap();
    assert_eq!(got.status(), StatusCode::OK);
    assert_eq!(got.headers()["content-type"], "application/pdf");
    assert_eq!(got.bytes().await.unwrap().as_ref(), b"%PDF-1.7 brief");
    for wrong in [key, "ft_nope"] {
        let r = http().get(url).bearer_auth(wrong).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    }

    // Given once: a second run is refused it, and so is another agent's.
    let (status, why) = ask(json!([{ "upload": id }])).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    assert!(why.to_string().contains("given to a run already"), "{why}");
    let group = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["group_id"]
        .clone();
    let other: Value = http()
        .post(format!("{addr}/v1/members"))
        .bearer_auth(key)
        .json(&json!({ "kind": "agent", "name": "Orin", "group_id": group }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let other = other["id"].as_str().unwrap();
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let revised = http()
        .put(format!("{addr}/v1/agents/{other}/settings"))
        .bearer_auth(key)
        .json(
            &json!({ "instructions": "Read.", "profile_id": profile, "model": "qwen2.5:7b",
                        "daily_budget_usd": 5.0 }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);
    let r = http()
        .post(format!("{addr}/v1/runs"))
        .bearer_auth(key)
        .json(&json!({ "agent_id": other, "task": "Read it.",
                       "inputs": [{ "upload": again["id"] }] }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let why: Value = r.json().await.unwrap();
    assert!(why.to_string().contains("another agent"), "{why}");

    // The audit chain names what was given, never what it says.
    let pool = pool(&st.url).unwrap();
    let conn = pool.get().await.unwrap();
    let given: String = conn
        .query_one(
            "SELECT data FROM agent_runtime.audit_events WHERE action = 'run.inputs_given'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    assert!(
        given.contains("brief.pdf") && !given.contains("PDF-1.7"),
        "{given}"
    );
    let untrusted: bool = conn
        .query_one(
            "SELECT memory_untrusted FROM agent_runtime.runs WHERE id::text = $1",
            &[&run_id],
        )
        .await
        .unwrap()
        .get(0);
    assert!(untrusted, "a given file is outside content");

    // A person adds a file to a folder, or a key with files:write: listed
    // at once.
    let add = |auth: &str| {
        http()
            .post(format!("{addr}/v1/files/upload"))
            .query(&[("folder", "Shared/Launch"), ("name", "plan.md")])
            .bearer_auth(auth.to_string())
            .body("# Plan\nShip it.\n")
            .send()
    };
    let r = add(&session).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    assert_eq!(
        r.json::<Value>().await.unwrap()["path"],
        "Shared/Launch/plan.md"
    );
    let r = add(key).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    assert_eq!(
        r.json::<Value>().await.unwrap()["path"],
        "Shared/Launch/plan (2).md",
        "a taken name is numbered"
    );
    let listed: Value = http()
        .get(format!("{addr}/v1/files"))
        .query(&[("folder", "Shared/Launch")])
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let names: Vec<&str> = listed["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["name"].as_str())
        .collect();
    assert_eq!(names, ["plan (2).md", "plan.md"], "{listed}");

    // A person reads a text file's words, changes them and saves them
    // over it; a note is made by saving it (RFC 0029).
    let text = |path: &str| {
        http()
            .get(format!("{addr}/v1/files/text"))
            .query(&[("path", path)])
            .bearer_auth(session.to_string())
            .send()
    };
    let r = text("Shared/Launch/plan.md").await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(
        r.json::<Value>().await.unwrap()["text"],
        "# Plan\nShip it.\n"
    );
    let save = |path: &str, words: &str| {
        http()
            .put(format!("{addr}/v1/files/text"))
            .bearer_auth(session.to_string())
            .json(&json!({ "path": path, "text": words }))
            .send()
    };
    let r = save("Shared/Launch/plan.md", "# Plan\nShip it on Friday.\n")
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK, "{}", r.text().await.unwrap());
    let r = text("Shared/Launch/plan.md").await.unwrap();
    assert_eq!(
        r.json::<Value>().await.unwrap()["text"],
        "# Plan\nShip it on Friday.\n"
    );
    let r = save("Notes/first.md", "# First\n").await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let made = r.json::<Value>().await.unwrap();
    assert_eq!(made["path"], "Notes/first.md");
    assert_eq!(made["bytes"], 8);
    assert!(made["modified"].as_u64().unwrap() > 0, "{made}");
    let r = text("Notes/first.md").await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["text"], "# First\n");
    // What is not there, what is the store's own and what leaves the
    // folder are refused.
    assert_eq!(
        text("Shared/Launch/none.md").await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    for bad in ["plan.md", ".versions/Shared/x.md", "Shared/../etc/x.md"] {
        let r = save(bad, "x").await.unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
}

/// One request with a bearer token and an optional body: its status and
/// its answer, `null` when it has none.
async fn call(
    method: reqwest::Method,
    addr: &str,
    token: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut req = http()
        .request(method, format!("{addr}{path}"))
        .bearer_auth(token);
    if let Some(b) = body {
        req = req.json(&b);
    }
    let resp = req.send().await.unwrap();
    let status = resp.status();
    let text = resp.text().await.unwrap();
    (status, serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// The document's sections, each connection without what it needs, which
/// is the project's own and never moves.
fn movable(document: &Value) -> Value {
    let mut sections = document["sections"].clone();
    if let Some(list) = sections["connections"].as_array_mut() {
        for c in list {
            c.as_object_mut().unwrap().remove("needs");
        }
    }
    sections
}

/// RFC 0024's exits: the project's settings read as one document hold no
/// key, only which keys are set; a dry run answers exactly the changes a
/// document makes; applied to a new project with the person's passkey,
/// they read back the same but for the keys; a newer document is refused,
/// and nothing is applied without the passkey.
#[tokio::test]
async fn a_projects_settings_move_as_one_document_without_its_keys() {
    use reqwest::Method;
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;

    const GITHUB: &str = "ghp_settings_test_token_0001";
    const BRAVE: &str = "brave_settings_test_key_0002";
    const BLUESKY: &str = "bsky-settings-test-pass-0003";
    let off = "http://127.0.0.1:9/";
    let a = start_with_broker(off).await;
    let (addr, key) = (a.addr.as_str(), a.key.as_str());
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let rosa = person_with_passkey(addr, key, "Rosa", &mut device).await;
    let session = sign_in(addr, &rosa, &mut device).await;

    // Something set in every section, and every key the connections take.
    for (method, path, body) in [
        (
            Method::PUT,
            "/v1/wake-settings",
            json!({ "on": true, "time_zone": "Europe/London",
            "from": "08:00", "to": "20:00", "days": [1, 2, 3, 4, 5], "daily_cap_usd": 1.0,
            "weekly_cap_usd": 5.0 }),
        ),
        (
            Method::PUT,
            "/v1/escalation-limits",
            json!({ "errors": 4, "approval_hours": 36 }),
        ),
        (
            Method::PUT,
            "/v1/policy",
            json!({ "rules": [{ "kind": "max_calls", "id": "two-searches",
            "tool": "web.search", "per_run": 2, "message": "Two searches a run.", "stop_after": 2 }] }),
        ),
        (Method::PUT, "/v1/memory/settings", json!({ "tokens": 900 })),
        (
            Method::PUT,
            "/v1/notifications/settings",
            json!({ "time_zone": "Europe/London",
            "quiet_from": "22:00", "quiet_to": "07:00", "digest_at": "08:30" }),
        ),
        (
            Method::PUT,
            "/v1/connections/github/settings",
            json!({ "repo": "desk/work" }),
        ),
        (
            Method::PUT,
            "/v1/connections/github/limits",
            json!({ "per_run": 5, "per_day": 50 }),
        ),
        (
            Method::PUT,
            "/v1/connections/github/application-actions",
            json!({ "actions": ["github.issues"] }),
        ),
        (
            Method::PUT,
            "/v1/connections/github/secrets/github_token",
            json!({ "value": GITHUB }),
        ),
        (
            Method::PUT,
            "/v1/connections/web/secrets/brave_search_api_key",
            json!({ "value": BRAVE }),
        ),
        (
            Method::PUT,
            "/v1/connections/bluesky/settings",
            json!({ "handle": "desk.bsky.social" }),
        ),
        (
            Method::PUT,
            "/v1/connections/bluesky/secrets/bluesky_app_password",
            json!({ "value": BLUESKY }),
        ),
    ] {
        let (status, body) = call(method, addr, &session, path, Some(body)).await;
        assert!(status.is_success(), "{path}: {status} {body}");
    }
    let (status, profile) = call(
        Method::POST,
        addr,
        key,
        "/v1/profiles",
        Some(json!({
        "name": "Local", "kind": "compatible", "service_url": "http://127.0.0.1:7171",
        "key_env": "AW_LOCAL_KEY" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{profile}");
    let (status, _) = call(
        Method::PUT,
        addr,
        key,
        "/v1/tiers/3",
        Some(json!({
        "model": "deepseek-v4-pro", "profile_id": profile["id"], "harness": "pi" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = call(
        Method::POST,
        addr,
        key,
        "/v1/tools",
        Some(json!({ "name": "bluesky.post", "kind": "connector" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);

    // A key reads every section but the person's own; no key is in it,
    // only whether each is set. Reading is in the chain.
    let (status, by_key) = call(Method::GET, addr, key, "/v1/settings", None).await;
    assert_eq!(status, StatusCode::OK, "{by_key}");
    assert!(by_key["sections"].get("you").is_none());
    let (_, document) = call(Method::GET, addr, &session, "/v1/settings", None).await;
    assert_eq!(document["agentfellows_settings"], 1);
    assert_eq!(document["sections"]["you"]["quiet_from"], "22:00");
    assert_eq!(document["sections"]["memory"]["tokens"], 900);
    assert_eq!(
        document["sections"]["models"]["tiers"][0]["profile"],
        "Local"
    );
    let text = document.to_string();
    for secret in [GITHUB, BRAVE, BLUESKY] {
        assert!(!text.contains(secret), "a key is in the document");
    }
    let github = document["sections"]["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "github")
        .unwrap()
        .clone();
    assert_eq!(
        github["needs"],
        json!([{ "secret": "github_token", "set": true }])
    );
    assert_eq!(github["settings"]["repo"], "desk/work");
    let (_, chain) = call(Method::GET, addr, key, "/v1/audit?area=settings", None).await;
    assert!(chain.to_string().contains("settings.read"));

    // The document as it is changes nothing; one change in each section is
    // answered exactly.
    let dry = "/v1/settings?dry_run=true";
    let (status, same) = call(Method::PUT, addr, &session, dry, Some(document.clone())).await;
    assert_eq!(status, StatusCode::OK, "{same}");
    assert_eq!(same["sections"], json!([]), "{same}");
    assert_eq!(same["needs_passkey"], true);
    let mut changed = document.clone();
    let s = &mut changed["sections"];
    s["wake"]["from"] = json!("09:00");
    s["escalation"]["limits"]["errors"] = json!(5);
    s["policy"]["rules"][0]["per_run"] = json!(3);
    s["memory"]["tokens"] = json!(800);
    s["models"]["tiers"][0]["model"] = json!("deepseek-v4-flash");
    s["decide_with"][0]["with"] = json!("session");
    s["you"]["digest_at"] = json!("09:00");
    for c in s["connections"].as_array_mut().unwrap() {
        if c["name"] == "github" {
            c["limits"]["per_day"] = json!(60);
        }
    }
    s["later"] = json!({ "anything": true });
    let (_, run) = call(Method::PUT, addr, &session, dry, Some(changed.clone())).await;
    let got: Vec<(String, String)> = run["sections"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|sec| {
            sec["changes"].as_array().unwrap().iter().map(move |c| {
                (
                    sec["name"].as_str().unwrap().to_string(),
                    c["path"].as_str().unwrap().to_string(),
                )
            })
        })
        .collect();
    let want: Vec<(String, String)> = [
        ("wake", "/from"),
        ("escalation", "/limits/errors"),
        ("policy", "/rules"),
        ("memory", "/tokens"),
        ("models", "/tiers/T3/model"),
        ("connections", "/github/limits/per_day"),
        ("decide_with", "/bluesky.post/with"),
        ("you", "/digest_at"),
    ]
    .iter()
    .map(|(a, b)| (a.to_string(), b.to_string()))
    .collect();
    assert_eq!(got, want, "{run}");
    assert_eq!(run["unknown"], json!(["later"]));
    let newer = json!({ "agentfellows_settings": 2, "sections": {} });
    let (status, why) = call(Method::PUT, addr, &session, dry, Some(newer)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(why.to_string().contains("version 2"), "{why}");

    // Nothing is applied without the passkey: not by PUT, not by a key,
    // and not by an answer signed for other sections.
    let (status, _) = call(
        Method::PUT,
        addr,
        &session,
        "/v1/settings",
        Some(changed.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let lower = json!({ "document": changed, "sections": ["decide_with"] });
    let (status, _) = call(
        Method::POST,
        addr,
        key,
        "/v1/settings/start",
        Some(lower.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let mut answer = passkey_answer(
        addr,
        &session,
        "/v1/settings/start",
        lower.clone(),
        &mut device,
    )
    .await;
    answer["sections"] = json!(["memory"]);
    let (status, _) = call(
        Method::POST,
        addr,
        &session,
        "/v1/settings/finish",
        Some(answer),
    )
    .await;
    assert_eq!(
        status,
        StatusCode::BAD_REQUEST,
        "signed for decide_with alone"
    );
    let (_, tools) = call(Method::GET, addr, key, "/v1/tools", None).await;
    assert!(
        tools.to_string().contains("\"decide_with\":\"passkey\""),
        "{tools}"
    );
    let answer = passkey_answer(addr, &session, "/v1/settings/start", lower, &mut device).await;
    let (status, applied) = call(
        Method::POST,
        addr,
        &session,
        "/v1/settings/finish",
        Some(answer),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    assert_eq!(applied["applied"], json!(["decide_with"]));
    let (_, now) = call(Method::GET, addr, &session, "/v1/settings", None).await;
    assert_eq!(now["sections"]["decide_with"][0]["with"], "session");

    // A new project takes the first's document whole: it reads back the
    // same, but for its keys, which are named as needed.
    let b = start_with_broker(off).await;
    let mut device_b = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let ana = person_with_passkey(&b.addr, &b.key, "Ana", &mut device_b).await;
    let session_b = sign_in(&b.addr, &ana, &mut device_b).await;
    let (status, _) = call(
        Method::POST,
        &b.addr,
        &b.key,
        "/v1/tools",
        Some(json!({ "name": "bluesky.post", "kind": "connector" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let (_, run) = call(
        Method::PUT,
        &b.addr,
        &session_b,
        dry,
        Some(document.clone()),
    )
    .await;
    let needs = run["needs"].to_string();
    for secret in [
        "github_token",
        "brave_search_api_key",
        "bluesky_app_password",
    ] {
        assert!(
            needs.contains(secret),
            "{secret} is named as needed: {needs}"
        );
    }
    let all: Vec<&str> = document["sections"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let body = json!({ "document": document, "sections": all });
    let answer = passkey_answer(
        &b.addr,
        &session_b,
        "/v1/settings/start",
        body,
        &mut device_b,
    )
    .await;
    let (status, applied) = call(
        Method::POST,
        &b.addr,
        &session_b,
        "/v1/settings/finish",
        Some(answer),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{applied}");
    let (_, moved) = call(Method::GET, &b.addr, &session_b, "/v1/settings", None).await;
    assert_eq!(movable(&moved), movable(&document));
    let (_, chain) = call(
        Method::GET,
        &b.addr,
        &b.key,
        "/v1/audit?area=settings",
        None,
    )
    .await;
    let imported = chain["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "settings.imported")
        .unwrap()
        .clone();
    let data = data_of(&imported);
    assert_eq!(data["digest"], applied["digest"]);
    assert!(
        !imported.to_string().contains("desk/work"),
        "never what it holds"
    );
}

/// Briefs (RFC 0025): a person opens a brief; its lead hands out two
/// pieces, each member hands in its result, which wakes the lead, who
/// proposes; the person returns it with a comment, the lead proposes
/// again, and the person approves it. Each run is given the brief and the
/// tools of its part; nobody does another's piece.
#[tokio::test]
async fn a_lead_and_two_members_carry_a_brief_to_a_proposal() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let ben = agent_on(&addr, &key, &fake, 5.0).await;
    let profile: Value = http()
        .get(format!("{addr}/v1/profiles"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let profile_id = profile["profiles"][0]["id"].clone();
    // Every run waits, so the test calls the tools as it.
    let hang = |id: String| {
        let (addr, key, profile_id) = (addr.clone(), key.clone(), profile_id.clone());
        async move {
            let set = http()
                .put(format!("{addr}/v1/agents/{id}/settings"))
                .bearer_auth(&key)
                .json(
                    &json!({ "instructions": "Wait: hang.", "profile_id": profile_id,
                                "model": "qwen2.5:7b", "daily_budget_usd": 5.0 }),
                )
                .send()
                .await
                .unwrap();
            assert_eq!(set.status(), StatusCode::OK);
            id
        }
    };
    let new_agent = |name: &'static str| {
        let (addr, key) = (addr.clone(), key.clone());
        async move {
            let a: Value = http()
                .post(format!("{addr}/v1/members"))
                .bearer_auth(&key)
                .json(&json!({ "kind": "agent", "name": name }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            a["id"].as_str().unwrap().to_string()
        }
    };
    let ben = hang(ben).await;
    let ada = hang(new_agent("Ada").await).await;
    let cy = hang(new_agent("Cy").await).await;
    let session = signed_in_person(&addr, &key, "Rosa").await;

    let request = json!({ "title": "Launch", "request": "Plan the launch: audience and channels.",
                          "lead_id": ben, "members": [ada, cy] });
    let (plain, _) = key_with(&addr, &key, "plain", &["runs:read"]).await;
    let refused = http()
        .post(format!("{addr}/v1/briefs"))
        .bearer_auth(&plain)
        .json(&request)
        .send()
        .await
        .unwrap();
    assert_eq!(
        refused.status(),
        StatusCode::FORBIDDEN,
        "a key needs briefs:write (RFC 0027)"
    );
    let opened = http()
        .post(format!("{addr}/v1/briefs"))
        .bearer_auth(&session)
        .json(&request)
        .send()
        .await
        .unwrap();
    assert_eq!(opened.status(), StatusCode::CREATED);
    let brief: Value = opened.json().await.unwrap();
    let id = brief["id"].as_str().unwrap().to_string();
    assert_eq!(brief["state"], "planning", "{brief}");
    assert_eq!(brief["lead"]["name"], "Ben");
    assert_eq!(brief["budget_usd"], 2.0);
    assert_eq!(brief["max_runs"], 12);

    // A run of `agent` going now and not `seen`: its id, session, and the
    // gateway's address and token.
    let running = |agent: String, seen: Vec<String>| {
        let (addr, key, fake) = (addr.clone(), key.clone(), fake.clone());
        async move {
            for _ in 0..500 {
                let runs: Value = http()
                    .get(format!("{addr}/v1/runs?agent_id={agent}"))
                    .bearer_auth(&key)
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                if let Some(r) = runs["runs"].as_array().unwrap().iter().find(|r| {
                    r["status"] != "ended"
                        && r["session_id"].is_string()
                        && !seen.contains(&r["id"].as_str().unwrap().to_string())
                }) {
                    let session = r["session_id"].as_str().unwrap().to_string();
                    let service = fake.manifest(&session)["tools"]["services"][0].clone();
                    return (
                        r["id"].as_str().unwrap().to_string(),
                        session,
                        service["url"].as_str().unwrap().to_string(),
                        service["token"].as_str().unwrap().to_string(),
                    );
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
            panic!("no run of {agent} started");
        }
    };
    let call = |run: (String, String, String, String), tool: &'static str, args: Value| async move {
        let (_, session, url, token) = run;
        let (_, answer) = mcp(
            &url,
            &token,
            &session,
            "tools/call",
            json!({ "name": tool, "arguments": args }),
        )
        .await;
        answer["result"].clone()
    };
    let names = |run: (String, String, String, String)| async move {
        let (_, session, url, token) = run;
        let (_, listed) = mcp(&url, &token, &session, "tools/list", json!({})).await;
        let mut names: Vec<String> = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        names
    };
    let stop = |run_id: String| {
        let (addr, key) = (addr.clone(), key.clone());
        async move {
            let r = http()
                .post(format!("{addr}/v1/runs/{run_id}/stop"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap();
            assert!(r.status().is_success(), "{}", r.status());
        }
    };

    // The lead plans.
    let lead1 = running(ben.clone(), vec![]).await;
    assert!(
        fake.prompt(&lead1.1)
            .contains("The brief \u{201c}Launch\u{201d}")
    );
    assert!(fake.prompt(&lead1.1).contains("You lead it"));
    assert_eq!(
        names(lead1.clone()).await,
        [
            "brief_ask",
            "brief_assign",
            "brief_plan",
            "brief_propose",
            "brief_result"
        ]
    );
    let planned = call(
        lead1.clone(),
        "brief_plan",
        json!({ "pieces": [
        { "title": "Audience", "assignee": "ada", "done_when": "Who comes first" },
        { "title": "Channels", "assignee": cy, "done_when": "Each costed" },
    ] }),
    )
    .await;
    assert_eq!(
        planned["structuredContent"]["woken"],
        json!([1, 2]),
        "{planned}"
    );
    let early = call(lead1.clone(), "brief_propose", json!({ "text": "Done." })).await;
    assert_eq!(early["isError"], true, "{early}");
    assert!(
        early["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("still being worked on")
    );
    stop(lead1.0.clone()).await;

    // Each member does its own piece only.
    let ada1 = running(ada.clone(), vec![]).await;
    assert_eq!(names(ada1.clone()).await, ["brief_result"]);
    assert!(
        fake.prompt(&ada1.1).contains("piece 1"),
        "{}",
        fake.prompt(&ada1.1)
    );
    let not_hers = call(
        ada1.clone(),
        "brief_result",
        json!({ "piece": 2, "text": "Mine?" }),
    )
    .await;
    assert_eq!(not_hers["isError"], true, "{not_hers}");
    let audience = call(
        ada1.clone(),
        "brief_result",
        json!({ "piece": 1, "text": "Solo founders first." }),
    )
    .await;
    assert_ne!(audience["isError"], true, "{audience}");
    stop(ada1.0.clone()).await;
    let cy1 = running(cy.clone(), vec![]).await;
    let channels = call(
        cy1.clone(),
        "brief_result",
        json!({ "piece": 2, "text": "Reddit, 20 pounds." }),
    )
    .await;
    assert_ne!(channels["isError"], true, "{channels}");
    stop(cy1.0.clone()).await;

    // The results wake the lead, whose run is given them; it proposes.
    let lead2 = running(ben.clone(), vec![lead1.0.clone()]).await;
    let prompt = fake.prompt(&lead2.1);
    assert!(prompt.contains("Result: Solo founders first."), "{prompt}");
    assert!(prompt.contains("Result: Reddit, 20 pounds."), "{prompt}");
    let proposed = call(
        lead2.clone(),
        "brief_propose",
        json!({ "text": "Solo founders, on Reddit." }),
    )
    .await;
    assert_ne!(proposed["isError"], true, "{proposed}");
    stop(lead2.0.clone()).await;

    let get = || {
        let r = http()
            .get(format!("{addr}/v1/briefs/{id}"))
            .bearer_auth(&session)
            .send();
        async move { r.await.unwrap().json::<Value>().await.unwrap() }
    };
    let b = get().await;
    assert_eq!(b["state"], "proposed", "{b}");
    assert_eq!(b["proposal"], "Solo founders, on Reddit.");
    assert_eq!(b["pieces"][0]["state"], "done");
    assert_eq!(b["pieces"][1]["result"], "Reddit, 20 pounds.");

    let decide = |body: Value| {
        let r = http()
            .post(format!("{addr}/v1/briefs/{id}/decide"))
            .bearer_auth(&session)
            .json(&body)
            .send();
        async move { r.await.unwrap() }
    };
    assert_eq!(
        decide(json!({ "decision": "return" })).await.status(),
        StatusCode::BAD_REQUEST,
        "a return needs a comment"
    );
    assert_eq!(
        decide(json!({ "decision": "return", "comment": "Add a budget." }))
            .await
            .status(),
        StatusCode::OK
    );
    // The lead is woken with the comment, and proposes again.
    let lead3 = running(ben.clone(), vec![lead1.0.clone(), lead2.0.clone()]).await;
    assert!(
        fake.prompt(&lead3.1)
            .contains("returned the proposal: Add a budget.")
    );
    let again = call(
        lead3.clone(),
        "brief_propose",
        json!({ "text": "Solo founders, on Reddit, 20 pounds." }),
    )
    .await;
    assert_ne!(again["isError"], true, "{again}");
    stop(lead3.0.clone()).await;
    assert_eq!(
        decide(json!({ "decision": "approve" })).await.status(),
        StatusCode::OK
    );
    let b = get().await;
    assert_eq!(b["state"], "done", "{b}");

    let entries: Value = http()
        .get(format!("{addr}/v1/briefs/{id}/entries"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let kinds: Vec<&str> = entries["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        [
            "request", "plan", "result", "result", "proposal", "returned", "proposal", "approved"
        ],
        "{entries}"
    );
    let said = http()
        .post(format!("{addr}/v1/briefs/{id}/entries"))
        .bearer_auth(&session)
        .json(&json!({ "text": "Thanks." }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        said.status(),
        StatusCode::BAD_REQUEST,
        "a brief that is done takes nothing more"
    );

    let audit: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let actions: Vec<&str> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["action"].as_str().unwrap())
        .collect();
    for a in [
        "brief.opened",
        "brief.planned",
        "brief.result",
        "brief.proposed",
        "brief.decided",
    ] {
        assert!(actions.contains(&a), "{a} in {actions:?}");
    }
}

/// Briefs (RFC 0025 step 2): a lead whose runs end without a step is woken
/// once more, then the brief waits for its person, who is told; the
/// person's answer wakes the lead. A lead asks its person a question, and
/// hands a piece to another department's head, who joins the brief.
#[tokio::test]
async fn a_stuck_brief_asks_its_person_and_a_head_joins() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    // Ben's runs answer and end, never calling a brief tool.
    let ben = agent_on(&addr, &key, &fake, 5.0).await;
    let session = signed_in_person(&addr, &key, "Rosa").await;
    let get = |id: String| {
        let r = http()
            .get(format!("{addr}/v1/briefs/{id}"))
            .bearer_auth(&session)
            .send();
        async move { r.await.unwrap().json::<Value>().await.unwrap() }
    };
    let until = |id: String, state: &'static str| async move {
        for _ in 0..600 {
            let b = get(id.clone()).await;
            if b["state"] == state {
                return b;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("brief {id} never {state}: {}", get(id.clone()).await);
    };
    let notices = || {
        let r = http()
            .get(format!("{addr}/v1/notifications"))
            .bearer_auth(&session)
            .send();
        async move { r.await.unwrap().text().await.unwrap() }
    };
    let open = |body: Value| {
        let r = http()
            .post(format!("{addr}/v1/briefs"))
            .bearer_auth(&session)
            .json(&body)
            .send();
        async move {
            let r = r.await.unwrap();
            assert_eq!(r.status(), StatusCode::CREATED);
            r.json::<Value>().await.unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string()
        }
    };
    let say = |id: String, text: &'static str| {
        let r = http()
            .post(format!("{addr}/v1/briefs/{id}/entries"))
            .bearer_auth(&session)
            .json(&json!({ "text": text }))
            .send();
        async move { assert_eq!(r.await.unwrap().status(), StatusCode::CREATED) }
    };

    let stuck =
        open(json!({ "title": "Prices", "request": "Set our prices.", "lead_id": ben })).await;
    let b = until(stuck.clone(), "waiting").await;
    assert!(
        b["waiting_for"].as_str().unwrap().contains("last two runs"),
        "{b}"
    );
    assert_eq!(b["runs"], 2, "woken once more, then waits: {b}");
    assert!(
        notices().await.contains("brief.stuck"),
        "the person is told"
    );
    say(stuck.clone(), "Start with a free plan.").await;
    assert_ne!(
        get(stuck.clone()).await["state"],
        "waiting",
        "the answer wakes the lead"
    );
    let b = until(stuck.clone(), "waiting").await;
    assert_eq!(b["runs"], 4, "{b}");

    // Cleo leads and waits in each run; Dee heads Finance.
    let profile: Value = http()
        .get(format!("{addr}/v1/profiles"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let profile_id = profile["profiles"][0]["id"].clone();
    let finance: Value = http()
        .post(format!("{addr}/v1/groups"))
        .bearer_auth(&key)
        .json(&json!({ "name": "Finance" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let finance_id = finance["id"].as_str().unwrap().to_string();
    let mut ids = Vec::new();
    for (name, group) in [("Cleo", None), ("Dee", Some(finance_id.clone()))] {
        let a: Value = http()
            .post(format!("{addr}/v1/members"))
            .bearer_auth(&key)
            .json(&json!({ "kind": "agent", "name": name, "group_id": group }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = a["id"].as_str().unwrap().to_string();
        let set = http()
            .put(format!("{addr}/v1/agents/{id}/settings"))
            .bearer_auth(&key)
            .json(
                &json!({ "instructions": "Wait: hang.", "profile_id": profile_id,
                            "model": "qwen2.5:7b", "daily_budget_usd": 5.0 }),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(set.status(), StatusCode::OK);
        ids.push(id);
    }
    let (cleo, dee) = (ids[0].clone(), ids[1].clone());
    let led = http()
        .put(format!("{addr}/v1/groups/{finance_id}"))
        .bearer_auth(&key)
        .json(&json!({ "name": "Finance", "lead_id": dee }))
        .send()
        .await
        .unwrap();
    assert_eq!(led.status(), StatusCode::OK);

    let launch =
        open(json!({ "title": "Launch", "request": "Plan the launch.", "lead_id": cleo })).await;
    let mut run = None;
    for _ in 0..500 {
        let runs: Value = http()
            .get(format!("{addr}/v1/runs?agent_id={cleo}"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(r) = runs["runs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["session_id"].is_string() && r["status"] != "ended")
        {
            run = Some(r.clone());
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let run = run.expect("Cleo's run started");
    let session_id = run["session_id"].as_str().unwrap();
    assert!(
        fake.prompt(session_id).contains("Dee (Finance)"),
        "the lead is told of other departments' heads: {}",
        fake.prompt(session_id)
    );
    let service = fake.manifest(session_id)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let (_, planned) = mcp(url, token, session_id, "tools/call", json!({ "name": "brief_plan",
        "arguments": { "pieces": [{ "title": "Price it", "assignee": "Dee", "done_when": "A price" }] } })).await;
    assert_ne!(planned["result"]["isError"], true, "{planned}");
    let (_, asked) = mcp(
        url,
        token,
        session_id,
        "tools/call",
        json!({ "name": "brief_ask",
        "arguments": { "question": "Which market first?" } }),
    )
    .await;
    assert_ne!(asked["result"]["isError"], true, "{asked}");
    let b = get(launch.clone()).await;
    assert_eq!(b["state"], "waiting", "{b}");
    assert_eq!(b["waiting_for"], "Which market first?");
    assert_eq!(b["members"][0]["name"], "Dee", "the head joined: {b}");
    assert!(notices().await.contains("brief.asked"));
    say(launch.clone(), "The UK first.").await;
    assert_eq!(
        get(launch.clone()).await["state"],
        "working",
        "a piece is out"
    );
}

/// Rooms (RFC 0021): a person waits on what they said, so a room is
/// answered outside the hours for woken work; with woken work off, the
/// room is told at once why the agent is not answering.
#[tokio::test]
async fn a_room_is_answered_outside_working_hours_and_told_when_not() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let ben = agent_on(&addr, &key, &fake, 5.0).await;
    let session = signed_in_person(&addr, &key, "Rosa").await;
    let settings = |body: Value| {
        let r = http()
            .put(format!("{addr}/v1/wake-settings"))
            .bearer_auth(&key)
            .json(&body)
            .send();
        async move { assert_eq!(r.await.unwrap().status(), StatusCode::OK) }
    };
    // Hours that open in two hours' time, so not now.
    let hour = |h: i64| {
        (chrono::Utc::now() + chrono::Duration::hours(h))
            .format("%H:00")
            .to_string()
    };
    settings(json!({ "from": hour(2), "to": hour(3) })).await;

    let room: Value = http()
        .post(format!("{addr}/v1/rooms"))
        .bearer_auth(&session)
        .json(&json!({ "title": "Launch", "agents": [ben] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = room["id"].as_str().unwrap().to_string();
    assert_eq!(room["answering"], json!([]), "{room}");
    let say = |text: &str| {
        let r = http()
            .post(format!("{addr}/v1/rooms/{id}/posts"))
            .bearer_auth(&session)
            .json(&json!({ "text": text }))
            .send();
        async move { assert_eq!(r.await.unwrap().status(), StatusCode::CREATED) }
    };
    let posts = || {
        let r = http()
            .get(format!("{addr}/v1/rooms/{id}/posts"))
            .bearer_auth(&session)
            .send();
        async move { r.await.unwrap().json::<Value>().await.unwrap()["posts"].clone() }
    };
    let wait_for = |n: usize| async move {
        for _ in 0..600 {
            if posts().await.as_array().unwrap().len() >= n {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        posts().await
    };

    // Outside the hours, Ben answers all the same.
    say("Any doubts about Friday?").await;
    let all = wait_for(2).await;
    let list = all.as_array().unwrap();
    assert_eq!(list.len(), 2, "{all}");
    assert_eq!(list[1]["kind"], "agent", "{all}");
    assert_eq!(list[1]["note"], false, "{all}");

    // Woken work off: the room hears why, once, as a note for Ben.
    settings(json!({ "on": false })).await;
    say("And the price?").await;
    let all = wait_for(4).await;
    let list = all.as_array().unwrap();
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    assert_eq!(posts().await.as_array().unwrap().len(), 4, "one note");
    let note = &list[3];
    assert_eq!(note["note"], true, "{all}");
    assert_eq!(note["name"], "Ben", "{all}");
    assert!(
        note["text"].as_str().unwrap().contains("woken work is off"),
        "{note}"
    );

    // Nothing answering now.
    let rooms: Value = http()
        .get(format!("{addr}/v1/rooms"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rooms["rooms"][0]["answering"], json!([]), "{rooms}");
}

/// A room's lead (RFC 0032): what the person says wakes the lead alone;
/// the lead's answer wakes the agent it names, whose answer wakes no one.
/// Agents are added and taken out, the last one stays, and an agent taken
/// out stops leading.
#[tokio::test]
async fn a_led_room_wakes_its_lead_and_the_agents_it_names() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let ben = agent_on(&addr, &key, &fake, 5.0).await;
    let profile: Value = http()
        .get(format!("{addr}/v1/profiles"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let profile_id = profile["profiles"][0]["id"].clone();
    let mut more = Vec::new();
    for name in ["Ada", "Cleo"] {
        let made: Value = http()
            .post(format!("{addr}/v1/members"))
            .bearer_auth(&key)
            .json(&json!({ "kind": "agent", "name": name }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let id = made["id"].as_str().unwrap().to_string();
        let set = http()
            .put(format!("{addr}/v1/agents/{id}/settings"))
            .bearer_auth(&key)
            .json(
                &json!({ "instructions": "Help.", "profile_id": profile_id, "model": "qwen2.5:7b",
                            "daily_budget_usd": 5.0 }),
            )
            .send()
            .await
            .unwrap();
        assert_eq!(set.status(), StatusCode::OK);
        more.push(id);
    }
    let (ada, cleo) = (more[0].clone(), more[1].clone());
    // Ben, who will lead, answers by naming Ada.
    let ben_now: Value = http()
        .get(format!("{addr}/v1/agents/{ben}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut settings = ben_now["settings"].clone();
    settings["instructions"] = json!("Lead the team.\nSay exactly: @Ada, please check the price.");
    let set = http()
        .put(format!("{addr}/v1/agents/{ben}/settings"))
        .bearer_auth(&key)
        .json(&settings)
        .send()
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let session = signed_in_person(&addr, &key, "Rosa").await;
    let call = |method: reqwest::Method, path: String, body: Value| {
        let r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(&session)
            .json(&body)
            .send();
        async move {
            let r = r.await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };

    // A lead must be one of the room's agents.
    let (status, _) = call(
        reqwest::Method::POST,
        "/v1/rooms".into(),
        json!({ "title": "Prices", "agents": [ben], "lead": ada }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, room) = call(
        reqwest::Method::POST,
        "/v1/rooms".into(),
        json!({ "title": "Prices", "agents": [ben, ada, cleo], "lead": ben }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{room}");
    assert_eq!(room["lead_id"], ben.as_str());
    let id = room["id"].as_str().unwrap().to_string();

    // The person's words wake Ben, who leads and names Ada; Ada answers;
    // Cleo, never named, does not.
    let (status, _) = call(
        reqwest::Method::POST,
        format!("/v1/rooms/{id}/posts"),
        json!({ "text": "Is the price right?" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let runs_of = |agent: String| {
        let r = http()
            .get(format!("{addr}/v1/runs?agent_id={agent}"))
            .bearer_auth(&key)
            .send();
        async move { r.await.unwrap().json::<Value>().await.unwrap()["runs"].clone() }
    };
    for _ in 0..600 {
        if runs_of(ada.clone())
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["status"] == "ended")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    tokio::time::sleep(std::time::Duration::from_secs(5)).await;
    let bens = runs_of(ben.clone()).await;
    assert_eq!(bens.as_array().unwrap().len(), 1, "{bens}");
    let prompt = fake.prompt(bens[0]["session_id"].as_str().unwrap());
    assert!(prompt.contains("You lead the room"), "{prompt}");
    assert!(
        prompt.contains("@Ada") && prompt.contains("@Cleo"),
        "{prompt}"
    );
    let adas = runs_of(ada.clone()).await;
    assert_eq!(adas.as_array().unwrap().len(), 1, "named once: {adas}");
    let prompt = fake.prompt(adas[0]["session_id"].as_str().unwrap());
    assert!(prompt.contains("You were named in the room"), "{prompt}");
    assert_eq!(runs_of(cleo.clone()).await.as_array().unwrap().len(), 0);

    // Without a lead, a message naming Cleo asks Cleo alone.
    let (_, room) = call(
        reqwest::Method::PUT,
        format!("/v1/rooms/{id}/lead"),
        json!({ "lead": null }),
    )
    .await;
    assert_eq!(room["lead_id"], Value::Null);
    let (status, _) = call(
        reqwest::Method::POST,
        format!("/v1/rooms/{id}/posts"),
        json!({ "text": "@Cleo, a word on the label?" }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    for _ in 0..600 {
        if runs_of(cleo.clone())
            .await
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["status"] == "ended")
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    assert_eq!(runs_of(cleo.clone()).await.as_array().unwrap().len(), 1);
    assert_eq!(
        runs_of(ben.clone()).await.as_array().unwrap().len(),
        1,
        "Ben not asked"
    );
    assert_eq!(
        runs_of(ada.clone()).await.as_array().unwrap().len(),
        1,
        "Ada not asked"
    );
    let (_, room) = call(
        reqwest::Method::PUT,
        format!("/v1/rooms/{id}/lead"),
        json!({ "lead": ben }),
    )
    .await;
    assert_eq!(room["lead_id"], ben.as_str());

    // Cleo out, then Ben out, who stops leading; Ada stays the last.
    let (status, room) = call(
        reqwest::Method::DELETE,
        format!("/v1/rooms/{id}/members/{cleo}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{room}");
    let (_, room) = call(
        reqwest::Method::DELETE,
        format!("/v1/rooms/{id}/members/{ben}"),
        Value::Null,
    )
    .await;
    assert_eq!(room["lead_id"], Value::Null, "{room}");
    let (status, _) = call(
        reqwest::Method::DELETE,
        format!("/v1/rooms/{id}/members/{ada}"),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "the last agent stays");

    // Cleo back, and made the lead; then none.
    let (status, room) = call(
        reqwest::Method::POST,
        format!("/v1/rooms/{id}/members"),
        json!({ "agent": cleo }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{room}");
    let (_, room) = call(
        reqwest::Method::PUT,
        format!("/v1/rooms/{id}/lead"),
        json!({ "lead": cleo }),
    )
    .await;
    assert_eq!(room["lead_id"], cleo.as_str());
    let (_, room) = call(
        reqwest::Method::PUT,
        format!("/v1/rooms/{id}/lead"),
        json!({ "lead": null }),
    )
    .await;
    assert_eq!(room["lead_id"], Value::Null);

    let audit = http()
        .get(format!("{addr}/v1/audit?limit=300"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    for action in ["room.lead_set", "room.member_added", "room.member_removed"] {
        assert!(audit.contains(action), "{action}");
    }
}

/// Rooms (RFC 0021 step 2): a person and two agents talk in one room. Three
/// messages said together wake each agent once, whose answer is said in
/// the room; its run is given the room, what it had not read marked new.
#[tokio::test]
async fn a_person_and_two_agents_talk_in_a_room() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let ben = agent_on(&addr, &key, &fake, 5.0).await;
    // A second agent, on the same model.
    let profile: Value = http()
        .get(format!("{addr}/v1/profiles"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let profile_id = profile["profiles"][0]["id"].clone();
    let ada: Value = http()
        .post(format!("{addr}/v1/members"))
        .bearer_auth(&key)
        .json(&json!({ "kind": "agent", "name": "Ada" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let ada = ada["id"].as_str().unwrap().to_string();
    let set = http()
        .put(format!("{addr}/v1/agents/{ada}/settings"))
        .bearer_auth(&key)
        .json(&json!({ "instructions": "Check facts.", "profile_id": profile_id, "model": "qwen2.5:7b",
                        "daily_budget_usd": 5.0 }))
        .send()
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let session = signed_in_person(&addr, &key, "Rosa").await;

    // An API key opens no room: rooms are a person's.
    let refused = http()
        .post(format!("{addr}/v1/rooms"))
        .bearer_auth(&key)
        .json(&json!({ "title": "Launch", "agents": [ben] }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);

    let opened = http()
        .post(format!("{addr}/v1/rooms"))
        .bearer_auth(&session)
        .json(&json!({ "title": "Launch", "agents": [ben, ada] }))
        .send()
        .await
        .unwrap();
    assert_eq!(opened.status(), StatusCode::CREATED);
    let room: Value = opened.json().await.unwrap();
    let id = room["id"].as_str().unwrap().to_string();
    let names: Vec<&str> = room["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    assert_eq!(names.len(), 3, "{room}");
    assert!(names.contains(&"Rosa") && names.contains(&"Ben") && names.contains(&"Ada"));

    // Three messages, said together.
    for text in [
        "We launch on Friday.",
        "The price is 12 pounds.",
        "Any doubts?",
    ] {
        let said = http()
            .post(format!("{addr}/v1/rooms/{id}/posts"))
            .bearer_auth(&session)
            .json(&json!({ "text": text }))
            .send()
            .await
            .unwrap();
        assert_eq!(said.status(), StatusCode::CREATED);
    }

    // Each agent answers once, in the room.
    let posts = || {
        let r = http()
            .get(format!("{addr}/v1/rooms/{id}/posts"))
            .bearer_auth(&session)
            .send();
        async move { r.await.unwrap().json::<Value>().await.unwrap()["posts"].clone() }
    };
    for _ in 0..600 {
        if posts().await.as_array().unwrap().len() >= 5 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    // A little longer: no third answer comes.
    tokio::time::sleep(std::time::Duration::from_secs(7)).await;
    let all = posts().await;
    let list = all.as_array().unwrap();
    assert_eq!(list.len(), 5, "three said, two answers: {all}");
    let answers: Vec<&str> = list
        .iter()
        .filter(|p| p["kind"] == "agent")
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    assert_eq!(answers.len(), 2, "{all}");
    assert!(
        answers.contains(&"Ben") && answers.contains(&"Ada"),
        "{answers:?}"
    );

    // Each agent ran once, with the room in its prompt, all three new.
    for agent in [&ben, &ada] {
        let runs: Value = http()
            .get(format!("{addr}/v1/runs?agent_id={agent}"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let runs = runs["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 1, "one run each: {runs:?}");
        let run = &runs[0];
        assert!(
            run["labels"]
                .as_array()
                .unwrap()
                .contains(&json!(format!("room:{id}"))),
            "{run}"
        );
        let prompt = fake.prompt(run["session_id"].as_str().unwrap());
        assert!(
            prompt.contains("The room \u{201c}Launch\u{201d}"),
            "{prompt}"
        );
        assert!(
            prompt.contains("Rosa (new): The price is 12 pounds."),
            "{prompt}"
        );
    }

    // The room lists as read for the person, who read it all.
    let rooms: Value = http()
        .get(format!("{addr}/v1/rooms"))
        .bearer_auth(&session)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(rooms["rooms"][0]["unread"], 0, "{rooms}");
    assert_eq!(rooms["rooms"][0]["posts"], 5, "{rooms}");
}

/// A stand-in for the code host's issue list of `desk/work`, newest first,
/// that a test adds issues to; it answers only the token.
async fn fake_issue_list() -> (String, Arc<std::sync::Mutex<Vec<Value>>>) {
    use axum::extract::{Request, State};
    use axum::http::HeaderMap;
    use axum::response::IntoResponse;
    let issues: Arc<std::sync::Mutex<Vec<Value>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
    let app = axum::Router::new()
        .fallback(
            |State(issues): State<Arc<std::sync::Mutex<Vec<Value>>>>,
             headers: HeaderMap,
             req: Request| async move {
                let authorised = headers.get("authorization").and_then(|v| v.to_str().ok())
                    == Some(&format!("Bearer {GITHUB_TOKEN}"));
                if !authorised {
                    return axum::http::StatusCode::UNAUTHORIZED.into_response();
                }
                match req.uri().path() {
                    "/repos/desk/work/issues" => {
                        axum::Json(Value::Array(issues.lock().unwrap().clone())).into_response()
                    }
                    _ => axum::Json(json!({ "permissions": { "push": true } })).into_response(),
                }
            },
        )
        .with_state(issues.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, issues)
}

/// RFC 0028: an application learns of a new issue and of a post to a
/// webhook address by reading a connection's events with a cursor.
#[tokio::test]
async fn an_application_reads_a_connections_events_with_a_cursor() {
    let (host, issues) = fake_issue_list().await;
    let s = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let (app, _) = key_with(
        addr,
        key,
        "intake",
        &["connection_events:read", "connection_events:write"],
    )
    .await;
    let (reader, _) = key_with(addr, key, "reader", &["connection_events:read"]).await;
    let (caller, _) = key_with(addr, key, "caller", &["connectors:call"]).await;
    let person_put = |path: &str, body: Value| {
        let r = http()
            .put(format!("{addr}{path}"))
            .bearer_auth(session.clone())
            .json(&body);
        async move { r.send().await.unwrap().status() }
    };
    assert_eq!(
        person_put(
            "/v1/connections/github/settings",
            json!({ "repo": "desk/work", "api": host })
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        person_put(
            "/v1/connections/github/secrets/github_token",
            json!({ "value": GITHUB_TOKEN })
        )
        .await,
        StatusCode::NO_CONTENT
    );
    let subscribe = |key: &str, body: Value| {
        let r = http()
            .post(format!("{addr}/v1/connections/github/event-subscriptions"))
            .bearer_auth(key.to_string())
            .json(&body);
        async move {
            let r = r.send().await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let events = |key: &str, query: &str| {
        let r = http()
            .get(format!("{addr}/v1/connections/github/events{query}"))
            .bearer_auth(key.to_string());
        async move {
            let r = r.send().await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };

    // Polling reads through an action a person must have allowed.
    let (status, why) = subscribe(&app, json!({ "kind": "issue.opened" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{why}");
    assert!(
        why["error"]["message"]
            .as_str()
            .unwrap()
            .contains("github.recent_issues")
    );
    assert_eq!(
        person_put(
            "/v1/connections/github/application-actions",
            json!({ "actions": ["github.recent_issues"] })
        )
        .await,
        StatusCode::OK
    );
    // The kind must be one the connector gives, and a poll no faster than
    // 30 seconds.
    let (status, why) = subscribe(&app, json!({ "kind": "email.received" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    let (status, _) = subscribe(&app, json!({ "kind": "issue.opened", "every_seconds": 5 })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = subscribe(&caller, json!({ "kind": "issue.opened" })).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a scope is needed");

    // One issue is there already; the first poll only notes it.
    let issue = |n: i64, title: &str, url: &str| {
        json!({ "number": n, "title": title, "state": "open",
            "html_url": format!("https://github.com/desk/work/{url}/{n}"),
            "created_at": "2026-11-12T08:00:00Z", "user": { "login": "ada" } })
    };
    issues.lock().unwrap().push(issue(1, "Old", "issues"));
    let (status, made) = subscribe(&app, json!({ "kind": "issue.opened" })).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    let (status, again) = subscribe(&app, json!({ "kind": "issue.opened" })).await;
    assert_eq!((status, &again["id"]), (StatusCode::OK, &made["id"]));
    let db = connect(&s.url).await;
    // A poll is done when the subscription's next one is a minute away.
    let polled = || async {
        for _ in 0..200 {
            let done: i64 = db
                .query_one(
                    "SELECT count(*) FROM agent_runtime.connection_event_subscriptions
                     WHERE kind = 'issue.opened' AND last_polled_at IS NOT NULL
                       AND next_poll_at > now() + interval '20 seconds'",
                    &[],
                )
                .await
                .unwrap()
                .get(0);
            if done == 1 {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("the poll did not run");
    };
    polled().await;
    let (status, page) = events(&reader, "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page, json!({ "events": [], "next": "0" }));

    // Two issues and a pull request arrive; the pull request is not an
    // issue.
    {
        let mut all = issues.lock().unwrap();
        all.insert(0, issue(2, "Pickup missed", "issues"));
        all.insert(0, issue(3, "A fix", "pull"));
        all.insert(0, issue(4, "Glass not taken", "issues"));
    }
    db.batch_execute(
        "UPDATE agent_runtime.connection_event_subscriptions
         SET next_poll_at = now() - interval '1 second'",
    )
    .await
    .unwrap();
    let page = loop {
        let (_, page) = events(&reader, "").await;
        if !page["events"].as_array().unwrap().is_empty() {
            break page;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    };
    let found = page["events"].as_array().unwrap();
    assert_eq!(found.len(), 2, "{page}");
    assert_eq!(found[0]["kind"], "issue.opened");
    assert_eq!(found[0]["key"], "2", "oldest first");
    assert_eq!(found[1]["key"], "4");
    assert_eq!(found[0]["subscription"], made["id"]);
    assert_eq!(found[0]["connection"], "github");
    assert_eq!(
        found[0]["data"],
        json!({ "number": 2, "title": "Pickup missed", "state": "open",
            "url": "https://github.com/desk/work/issues/2",
            "author": "ada", "created_at": "2026-11-12T08:00:00Z" })
    );
    // Read on from the cursor: nothing is new, and the cursor stays.
    let next = page["next"].as_str().unwrap().to_string();
    assert_eq!(next, found[1]["cursor"]);
    let (_, rest) = events(&reader, &format!("?after={next}")).await;
    assert_eq!(rest, json!({ "events": [], "next": next }));
    let first = found[0]["cursor"].as_str().unwrap();
    let (_, one) = events(&reader, &format!("?after={first}&limit=1")).await;
    assert_eq!(one["events"][0]["key"], "4");
    let (_, none) = events(&reader, "?kind=webhook.received").await;
    assert_eq!(none["events"], json!([]));
    let (status, _) = events(&reader, "?after=soon").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = events(&caller, "").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "reading needs its scope");

    // Polled again with the same issues, nothing is stored twice.
    db.batch_execute(
        "UPDATE agent_runtime.connection_event_subscriptions
         SET next_poll_at = now() - interval '1 second', last_polled_at = NULL",
    )
    .await
    .unwrap();
    polled().await;
    let stored: i64 = db
        .query_one("SELECT count(*) FROM agent_runtime.connection_events", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(stored, 2);

    // A webhook: its address is shown once and is the only secret.
    let (status, hook) = subscribe(&app, json!({ "kind": "webhook.received" })).await;
    assert_eq!(status, StatusCode::CREATED, "{hook}");
    let path = hook["hook_path"].as_str().unwrap().to_string();
    assert!(path.starts_with("/v1/hooks/afh_"));
    let (_, again) = subscribe(&app, json!({ "kind": "webhook.received" })).await;
    assert!(again.get("hook_path").is_none());
    let posted = http()
        .post(format!("{addr}{path}"))
        .json(&json!({ "name": "Ada", "bags": 3 }))
        .send()
        .await
        .unwrap();
    assert_eq!(posted.status(), StatusCode::ACCEPTED);
    let wrong = http()
        .post(format!("{addr}/v1/hooks/afh_nope"))
        .body("x")
        .send()
        .await
        .unwrap();
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);
    let (_, hooked) = events(&reader, "?kind=webhook.received").await;
    assert_eq!(hooked["events"].as_array().unwrap().len(), 1);
    assert_eq!(
        hooked["events"][0]["data"],
        json!({ "content_type": "application/json", "body": { "name": "Ada", "bags": 3 } })
    );
    let (_, all) = events(&reader, "").await;
    assert_eq!(all["events"].as_array().unwrap().len(), 3, "one feed");

    // Listing shows how polling stands, never the webhook's secret; ending
    // a subscription deletes its events.
    let listed: Value = http()
        .get(format!("{addr}/v1/connections/github/event-subscriptions"))
        .bearer_auth(&reader)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["subscriptions"].as_array().unwrap().len(), 2);
    assert_eq!(listed["subscriptions"][0]["failures"], 0);
    assert!(!listed.to_string().contains("afh_"));
    let ended = http()
        .delete(format!(
            "{addr}/v1/connections/github/event-subscriptions/{}",
            made["id"].as_str().unwrap()
        ))
        .bearer_auth(&app)
        .send()
        .await
        .unwrap();
    assert_eq!(ended.status(), StatusCode::NO_CONTENT);
    let (_, left) = events(&reader, "").await;
    assert_eq!(left["events"].as_array().unwrap().len(), 1);
    let missing = http()
        .get(format!("{addr}/v1/connections/nowhere/events"))
        .bearer_auth(&reader)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);
}

/// RFC 0034 step 1: a change every later run would be given waits for a
/// person. A change to the project's notes always waits; an agent's own
/// core notes wait when the run read outside content. Approved, the change
/// is made as the agent's, and the proposal keeps what it replaced.
#[tokio::test]
async fn a_change_to_notes_waits_for_a_person_and_is_made_on_approval() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;

    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, _) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    for tool in [
        json!({ "name": "web.read", "kind": "webhook", "url": app, "outside": true }),
        json!({ "name": "core_notes_set", "kind": "library" }),
        json!({ "name": "project_notes_set", "kind": "library" }),
    ] {
        let added: Value = http()
            .post(format!("{addr}/v1/tools"))
            .bearer_auth(&key)
            .json(&tool)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if tool["name"] == "project_notes_set" {
            assert_eq!(added["needs_approval"], true, "always waits: {added}");
        }
    }
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(
            &json!({ "instructions": "Keep notes.", "profile_id": profile, "model": "qwen2.5:7b",
                        "daily_budget_usd": 5.0,
                        "tools": ["web.read", "core_notes_set", "project_notes_set"] }),
        )
        .send()
        .await
        .unwrap();
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let rosa = person_with_passkey(&addr, &key, "Rosa", &mut device).await;

    let run = ask_run(&addr, &key, &agent, "hang around").await;
    let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
    let session = started["session_id"].as_str().unwrap();
    let service = fake.manifest(session)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    let call = |name: &'static str, text: &'static str| {
        mcp(
            url,
            token,
            session,
            "tools/call",
            json!({ "name": name, "arguments": { "text": text } }),
        )
    };
    let get = |path: String| {
        let request = http().get(format!("{addr}{path}")).bearer_auth(&key).send();
        async move { request.await.unwrap().json::<Value>().await.unwrap() }
    };

    // Before reading outside, Ben writes his own notes at once.
    let (_, wrote) = call("core_notes_set", "Rosa likes short answers.").await;
    assert_eq!(wrote["result"]["structuredContent"]["chars"], 25, "{wrote}");

    // The project's notes wait, whatever the run read.
    let (_, proposed) = call("project_notes_set", "Rosa runs a bakery in Leeds.").await;
    let about = proposed["result"]["structuredContent"].clone();
    assert_eq!(about["status"], "pending", "{proposed}");
    assert_eq!(get("/v1/project/notes".into()).await["text"], "");

    // After an outside read, his own notes wait too, marked untrusted.
    call("web.read", "the news").await;
    let (_, proposed) = call("core_notes_set", "Rosa wants a website.").await;
    let own = proposed["result"]["structuredContent"].clone();
    assert_eq!(own["status"], "pending", "{proposed}");
    let waiting = get(format!(
        "/v1/approvals/{}",
        own["approval_id"].as_str().unwrap()
    ))
    .await;
    assert_eq!(waiting["untrusted"], true, "{waiting}");
    assert_eq!(
        get(format!("/v1/agents/{agent}/core-notes")).await["text"],
        "Rosa likes short answers."
    );

    // Approved, each is made as Ben's, keeping what it replaced: a key
    // never decides, Rosa's session may, as it may write the notes itself.
    let session = sign_in(&addr, &rosa, &mut device).await;
    for (proposal, before) in [
        (about["approval_id"].as_str().unwrap(), ""),
        (
            own["approval_id"].as_str().unwrap(),
            "Rosa likes short answers.",
        ),
    ] {
        let by_key = http()
            .post(format!("{addr}/v1/approvals/{proposal}/decide"))
            .bearer_auth(&key)
            .json(&json!({ "decision": "approve" }))
            .send()
            .await
            .unwrap();
        assert_eq!(by_key.status(), StatusCode::FORBIDDEN);
        let decided: Value = http()
            .post(format!("{addr}/v1/approvals/{proposal}/decide"))
            .bearer_auth(&session)
            .json(&json!({ "decision": "approve" }))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(decided["status"], "approved", "{decided}");
        assert_eq!(decided["failure"], "", "{decided}");
        assert_eq!(decided["result"]["before"], before, "{decided}");
    }
    let project = get("/v1/project/notes".into()).await;
    assert_eq!(project["text"], "Rosa runs a bakery in Leeds.");
    assert_eq!(project["updated_by"]["kind"], "agent");
    let his = get(format!("/v1/agents/{agent}/core-notes")).await;
    assert_eq!(his["text"], "Rosa wants a website.");
    assert_eq!(his["updated_by"]["id"], agent.as_str());
}

/// RFC 0034 step 2: once the project keeps files, an agent's notes are
/// Markdown files in `Memory/` of its own folder. Its old records are
/// written into them once; `memory_remember` adds a dated line; `note_save`
/// keeps a whole note, dating what it adds, and waits for a person after
/// an outside read; every run is given the index, and no longer its own
/// records as memory.
#[tokio::test]
async fn an_agents_notes_are_files_it_keeps_and_is_shown() {
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;

    let secret = send(Method::POST, "/v1/webhook-secret", key, None).await.1;
    let (app, _) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    let tools = ["note_save", "knowledge_read", "memory_remember", "web.read"];
    for t in tools {
        let tool = if t == "web.read" {
            json!({ "name": t, "kind": "webhook", "url": app, "outside": true })
        } else {
            json!({ "name": t, "kind": "library" })
        };
        let (status, _) = send(Method::POST, "/v1/tools", key, Some(tool)).await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let profile = send(Method::GET, &format!("/v1/agents/{agent}"), key, None)
        .await
        .1["settings"]["profile_id"]
        .clone();
    let (status, why) = send(
        Method::PUT,
        &format!("/v1/agents/{agent}/settings"),
        key,
        Some(
            json!({ "instructions": "Keep notes.", "profile_id": profile, "model": "qwen2.5:7b",
                     "daily_budget_usd": 5.0, "tools": tools }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");

    // A preference kept as a record before the project kept files.
    let path = format!("/v1/agents/{agent}/memory");
    let old =
        json!({ "kind": "preference", "text": "Rosa wants no hashtags.", "trust": "trusted" });
    let (status, _) = send(Method::POST, &path, key, Some(old)).await;
    assert_eq!(status, StatusCode::CREATED);

    // The project's files are set up.
    let folder = st.socket.parent().unwrap().join("user/Files");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(&folder).unwrap();
    let (_, me) = send(Method::GET, "/v1/project", key, None).await;
    let project = me["id"].as_str().unwrap().to_string();
    {
        let pool = pool(&st.url).unwrap();
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        runtime::mcp::add_program(
            &tx,
            &Actor::owner(),
            &project,
            "kb",
            "Files",
            "documents",
            &runtime::mcp::Program {
                command: vec!["fella-fs".into()],
                env: Vec::new(),
                read: Vec::new(),
                change: vec![folder.to_string_lossy().into()],
                network: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let (status, store) = send(
        Method::PUT,
        "/v1/knowledge",
        &session,
        Some(json!({ "place": "kb" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{store}");

    // The worker writes the old preference into her notes, dated.
    let memory = folder.join("Agents/Ben/Memory");
    let mut moved = String::new();
    for _ in 0..200 {
        if let Ok(text) = std::fs::read_to_string(memory.join("preferences.md")) {
            moved = text;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(
        moved.contains("# Preferences\n- Rosa wants no hashtags. (20"),
        "{moved}"
    );

    let run = ask_run(addr, key, &agent, "Keep notes; hang on.").await;
    let run = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = run["session_id"].as_str().unwrap().to_string();
    let service = fake.manifest(&session_id)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    let call = |name: &str, arguments: Value| {
        let params = json!({ "name": name, "arguments": arguments });
        let (url, token, session_id) = (url.clone(), token.clone(), session_id.clone());
        async move {
            let r = mcp(&url, &token, &session_id, "tools/call", params).await.1["result"].clone();
            (
                r["isError"] == true,
                r["structuredContent"].clone(),
                r.to_string(),
            )
        }
    };
    let prompt = fake.prompt(&session_id);
    assert!(
        prompt.contains("## Your notes")
            && prompt.contains("Agents/Ben/Memory/preferences.md: Preferences"),
        "{prompt}"
    );
    assert!(
        !prompt.contains("Rosa wants no hashtags"),
        "her own records are no longer packed: {prompt}"
    );

    // A fact becomes a dated line; a note is kept whole, its new lines dated.
    let (refused, _, said) = call(
        "memory_remember",
        json!({ "kind": "fact", "text": "Acme pays in 30 days." }),
    )
    .await;
    assert!(!refused, "{said}");
    let facts = std::fs::read_to_string(memory.join("facts.md")).unwrap();
    assert!(
        facts.contains("# Facts\n- Acme pays in 30 days. (20"),
        "{facts}"
    );
    let (refused, saved, said) = call(
        "note_save",
        json!({ "name": "customers", "text": "# Customers\n- Acme is the biggest\n" }),
    )
    .await;
    assert!(!refused, "{said}");
    assert_eq!(saved["path"], "Agents/Ben/Memory/customers.md");
    let customers = std::fs::read_to_string(memory.join("customers.md")).unwrap();
    assert!(
        customers.contains("- Acme is the biggest (20"),
        "{customers}"
    );
    let (refused, _, said) = call("note_save", json!({ "name": "../escape", "text": "x" })).await;
    assert!(refused && said.contains("plain name"), "{said}");

    // After an outside read, a note waits for a person.
    call("web.read", json!({ "text": "the news" })).await;
    let (refused, waiting, said) = call(
        "note_save",
        json!({ "name": "customers", "text": "# Customers\n- Acme is the biggest (2026-01-01)\n- Bree buys yearly\n", "why": "Bree said so." }),
    )
    .await;
    assert!(!refused, "{said}");
    assert_eq!(waiting["status"], "pending", "{waiting}");
    let proposal = waiting["approval_id"].as_str().unwrap();
    let (status, decided) = send(
        Method::POST,
        &format!("/v1/approvals/{proposal}/decide"),
        &session,
        Some(json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    assert_eq!(decided["failure"], "", "{decided}");
    let customers = std::fs::read_to_string(memory.join("customers.md")).unwrap();
    assert!(customers.contains("- Bree buys yearly (20"), "{customers}");
    assert!(
        decided["result"]["before"]
            .as_str()
            .unwrap()
            .contains("Acme is the biggest"),
        "{decided}"
    );
}

/// RFC 0034 step 2's second half: a note keeps its earlier copies, read
/// and put back; it is put aside by moving it, its history and shares
/// going with it; and one note shared with an agent is listed in its
/// prompt and read, while the notes beside it stay closed to it.
#[tokio::test]
async fn a_note_keeps_its_history_is_put_aside_and_is_shared_alone() {
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;

    let folder = st.socket.parent().unwrap().join("user/Files");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(&folder).unwrap();
    let (_, me) = send(Method::GET, "/v1/project", key, None).await;
    let project = me["id"].as_str().unwrap().to_string();
    {
        let pool = pool(&st.url).unwrap();
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        runtime::mcp::add_program(
            &tx,
            &Actor::owner(),
            &project,
            "kb",
            "Files",
            "documents",
            &runtime::mcp::Program {
                command: vec!["fella-fs".into()],
                env: Vec::new(),
                read: Vec::new(),
                change: vec![folder.to_string_lossy().into()],
                network: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let (status, _) = send(
        Method::PUT,
        "/v1/knowledge",
        &session,
        Some(json!({ "place": "kb" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Three saves of a plan, two of them in the same second: none lost.
    for text in ["# Plan\nOne.\n", "# Plan\nTwo.\n", "# Plan\nThree.\n"] {
        let (status, saved) = send(
            Method::PUT,
            "/v1/files/text",
            key,
            Some(json!({ "path": "Notes/plan.md", "text": text })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
    }
    send(
        Method::PUT,
        "/v1/files/text",
        key,
        Some(json!({ "path": "Notes/diary.md", "text": "# Diary\nPrivate.\n" })),
    )
    .await;
    let (status, listed) = send(
        Method::GET,
        "/v1/files/versions?path=Notes/plan.md",
        key,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let versions = listed["versions"].as_array().unwrap().clone();
    assert_eq!(versions.len(), 2, "{listed}");
    let oldest = versions[1]["version"].as_str().unwrap().to_string();
    let (_, old) = send(
        Method::GET,
        &format!("/v1/files/text?path=Notes/plan.md&version={oldest}"),
        key,
        None,
    )
    .await;
    assert_eq!(old["text"], "# Plan\nOne.\n");

    // Put back: what was there is kept as a version too.
    let (status, _) = send(
        Method::POST,
        "/v1/files/restore",
        key,
        Some(json!({ "path": "Notes/plan.md", "version": oldest })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, now) = send(Method::GET, "/v1/files/text?path=Notes/plan.md", key, None).await;
    assert_eq!(now["text"], "# Plan\nOne.\n");
    let (_, listed) = send(
        Method::GET,
        "/v1/files/versions?path=Notes/plan.md",
        key,
        None,
    )
    .await;
    assert_eq!(listed["versions"].as_array().unwrap().len(), 3);

    // Shared alone with Ben, who is told of it and reads it, not its
    // neighbour.
    let (status, _) = send(
        Method::POST,
        "/v1/tools",
        key,
        Some(json!({ "name": "knowledge_read", "kind": "library" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let profile = send(Method::GET, &format!("/v1/agents/{agent}"), key, None)
        .await
        .1["settings"]["profile_id"]
        .clone();
    send(
        Method::PUT,
        &format!("/v1/agents/{agent}/settings"),
        key,
        Some(
            json!({ "instructions": "Plan.", "profile_id": profile, "model": "qwen2.5:7b",
                     "daily_budget_usd": 5.0, "tools": ["knowledge_read"] }),
        ),
    )
    .await;
    let (status, shared) = send(
        Method::PUT,
        "/v1/files/shares",
        &session,
        Some(json!({ "folder": "Notes/plan.md", "member": { "kind": "agent", "id": agent }, "role": "read" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shared}");
    let run = ask_run(addr, key, &agent, "Read the plan; hang on.").await;
    let run = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = run["session_id"].as_str().unwrap().to_string();
    let prompt = fake.prompt(&session_id);
    assert!(
        prompt.contains("## Notes shared with you") && prompt.contains("- Notes/plan.md: Plan ("),
        "{prompt}"
    );
    let service = fake.manifest(&session_id)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    let read = |path: &'static str| {
        let (url, token, session_id) = (url.clone(), token.clone(), session_id.clone());
        async move {
            let params = json!({ "name": "knowledge_read", "arguments": { "path": path } });
            mcp(&url, &token, &session_id, "tools/call", params).await.1["result"].clone()
        }
    };
    let plan = read("Notes/plan.md").await;
    assert_eq!(
        plan["structuredContent"]["text"], "# Plan\nOne.\n",
        "{plan}"
    );
    let diary = read("Notes/diary.md").await;
    assert_eq!(diary["isError"], true, "{diary}");

    // Put aside: moved with its history and its share; nothing removed.
    let aside = json!({ "from": "Notes/plan.md", "to": "Notes/Put aside/plan.md" });
    let (status, moved) = send(Method::POST, "/v1/files/move", key, Some(aside.clone())).await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    assert!(!folder.join("Notes/plan.md").exists());
    assert!(folder.join("Notes/Put aside/plan.md").exists());
    let (_, listed) = send(
        Method::GET,
        "/v1/files/versions?path=Notes/Put%20aside/plan.md",
        key,
        None,
    )
    .await;
    assert_eq!(listed["versions"].as_array().unwrap().len(), 3, "{listed}");
    let (status, _) = send(
        Method::POST,
        "/v1/files/move",
        key,
        Some(json!({ "from": "Notes/diary.md", "to": "Notes/Put aside/plan.md" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "never over a file");
    let (_, sharing) = send(
        Method::GET,
        "/v1/files/sharing?folder=Notes/Put%20aside/plan.md",
        key,
        None,
    )
    .await;
    assert_eq!(
        sharing["shares"][0]["member"]["id"],
        agent.as_str(),
        "{sharing}"
    );
}

/// RFC 0034 step 3: a private run may read memory but leaves nothing in
/// it, and is part of no conversation but its own; an agent whose memory
/// is off keeps nothing between runs, and is given none.
#[tokio::test]
async fn a_private_run_and_memory_off_keep_nothing() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());
    for t in ["memory_remember", "core_notes_set"] {
        http()
            .post(format!("{addr}/v1/tools"))
            .bearer_auth(key)
            .json(&json!({ "name": t, "kind": "library" }))
            .send()
            .await
            .unwrap();
    }
    let ben = agent_on(addr, key, &fake, 5.0).await;
    let get = |path: String| {
        let r = http().get(format!("{addr}{path}")).bearer_auth(key).send();
        async move { r.await.unwrap().json::<Value>().await.unwrap() }
    };
    let profile = get(format!("/v1/agents/{ben}")).await["settings"]["profile_id"].clone();
    let settings = |memory: &str| {
        json!({ "instructions": "Help.", "profile_id": profile, "model": "qwen2.5:7b",
                "daily_budget_usd": 5.0, "tools": ["memory_remember", "core_notes_set"],
                "memory": memory })
    };
    let put = |body: Value| {
        http()
            .put(format!("{addr}/v1/agents/{ben}/settings"))
            .bearer_auth(key)
            .json(&body)
            .send()
    };
    assert_eq!(
        put(settings("maybe")).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(put(settings("on")).await.unwrap().status(), StatusCode::OK);
    let episodes = |q: &'static str| {
        let path = format!("/v1/agents/{ben}/memory?kind=episode&q={q}");
        async move { get(path).await["records"].as_array().unwrap().len() }
    };
    let ended =
        |run: String| async move { wait_run(addr, key, &run, |r| r["status"] == "ended").await };

    // A private exchange, then an ordinary one in the same chat: the
    // ordinary run is not given it, and no episode keeps it.
    let private = ask_labelled(
        addr,
        key,
        &ben,
        "The gate code is 4721.",
        &["thread:chat", "private"],
    )
    .await;
    ended(private).await;
    let ordinary = ask_labelled(addr, key, &ben, "What is new today?", &["thread:chat"]).await;
    let run = ended(ordinary).await;
    let prompt = fake.prompt(run["session_id"].as_str().unwrap());
    assert!(!prompt.contains("4721"), "{prompt}");
    assert_eq!(episodes("4721").await, 0, "a private run writes no episode");
    assert_eq!(episodes("today").await, 1, "an ordinary one does");
    // A later private run of the chat is given the private exchange.
    let again = ask_labelled(
        addr,
        key,
        &ben,
        "And the code?",
        &["thread:chat", "private"],
    )
    .await;
    let run = ended(again).await;
    assert!(
        fake.prompt(run["session_id"].as_str().unwrap())
            .contains("4721")
    );

    // A private run may not keep anything, not even as a proposal.
    let hanging = ask_labelled(addr, key, &ben, "hang on", &["thread:side", "private"]).await;
    let run = wait_run(addr, key, &hanging, |r| r["session_id"].is_string()).await;
    let session = run["session_id"].as_str().unwrap().to_string();
    let service = fake.manifest(&session)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    for (tool, args) in [
        (
            "memory_remember",
            json!({ "kind": "fact", "text": "The gate code is 4721." }),
        ),
        ("core_notes_set", json!({ "text": "Gate code 4721." })),
    ] {
        let params = json!({ "name": tool, "arguments": args });
        let said = mcp(&url, &token, &session, "tools/call", params).await.1["result"].clone();
        assert_eq!(said["isError"], true, "{said}");
        assert!(said.to_string().contains("private"), "{said}");
    }
    let proposals = get("/v1/approvals?status=pending".into()).await;
    assert_eq!(
        proposals["approvals"].as_array().unwrap().len(),
        0,
        "{proposals}"
    );

    // Memory off: no memory given or written, and the tools refuse.
    assert_eq!(put(settings("off")).await.unwrap().status(), StatusCode::OK);
    let off = ask_labelled(addr, key, &ben, "Plain work, nothing new.", &[]).await;
    let run = ended(off).await;
    assert!(
        !fake
            .prompt(run["session_id"].as_str().unwrap())
            .contains("## Memory")
    );
    assert_eq!(episodes("Plain").await, 0, "no episode while memory is off");
    let hanging = ask_labelled(addr, key, &ben, "hang on", &[]).await;
    let run = wait_run(addr, key, &hanging, |r| r["session_id"].is_string()).await;
    let session = run["session_id"].as_str().unwrap().to_string();
    let service = fake.manifest(&session)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    let params =
        json!({ "name": "memory_remember", "arguments": { "kind": "fact", "text": "Anything." } });
    let said = mcp(&url, &token, &session, "tools/call", params).await.1["result"].clone();
    assert!(said.to_string().contains("switched off"), "{said}");
}

/// RFC 0034 step 4: once a day an agent that worked looks back over it
/// and proposes changes to its notes; a person decides them, unless the
/// agent may go ahead with what came from nothing outside. A pass leaves
/// no episode and is not itself work that asks for another.
#[tokio::test]
async fn a_daily_pass_proposes_changes_to_memory() {
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;

    let folder = st.socket.parent().unwrap().join("user/Files");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(&folder).unwrap();
    let (_, me) = send(Method::GET, "/v1/project", key, None).await;
    let project = me["id"].as_str().unwrap().to_string();
    let pool = pool(&st.url).unwrap();
    {
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        runtime::mcp::add_program(
            &tx,
            &Actor::owner(),
            &project,
            "kb",
            "Files",
            "documents",
            &runtime::mcp::Program {
                command: vec!["fella-fs".into()],
                env: Vec::new(),
                read: Vec::new(),
                change: vec![folder.to_string_lossy().into()],
                network: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    send(
        Method::PUT,
        "/v1/knowledge",
        &session,
        Some(json!({ "place": "kb" })),
    )
    .await;

    let ben = agent_on(addr, key, &fake, 5.0).await;
    let profile = send(Method::GET, &format!("/v1/agents/{ben}"), key, None)
        .await
        .1["settings"]["profile_id"]
        .clone();
    let settings = |instructions: &str, auto: bool| {
        json!({ "instructions": instructions, "profile_id": profile, "model": "qwen2.5:7b",
                "daily_budget_usd": 5.0, "memory_auto": auto })
    };
    let set = |body: Value| {
        send(
            Method::PUT,
            &format!("/v1/agents/{ben}/settings"),
            key,
            Some(body),
        )
    };

    // Nothing done yet: no pass.
    assert_eq!(runtime::memory_pass::ask_all(&pool).await.unwrap().0, 0);
    let work = ask_run(addr, key, &ben, "Draft the launch post for Acme.").await;
    wait_run(addr, key, &work, |r| r["status"] == "ended").await;

    // His passes hang, so the test calls their tools.
    set(settings("Help; hang on in each run.", false)).await;
    assert_eq!(runtime::memory_pass::ask_all(&pool).await.unwrap().0, 1);
    let pass_run = |n: usize| {
        let get = send(Method::GET, "/v1/runs?label=memory-pass", key, None);
        async move { get.await.1["runs"][n]["id"].as_str().unwrap().to_string() }
    };
    let first = pass_run(0).await;
    let run = wait_run(addr, key, &first, |r| r["session_id"].is_string()).await;
    let sid = run["session_id"].as_str().unwrap().to_string();
    let prompt = fake.prompt(&sid);
    assert!(prompt.contains("Once a day you look back"), "{prompt}");
    assert!(
        prompt.contains("Draft the launch post for Acme."),
        "{prompt}"
    );
    let service = fake.manifest(&sid)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    let (_, listed) = mcp(&url, &token, &sid, "tools/list", json!({})).await;
    let mut names: Vec<String> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "core_notes_set",
            "knowledge_read",
            "note_forget",
            "note_save",
            "project_notes_set"
        ],
        "{listed}"
    );
    let call = |url: String, token: String, sid: String, name: &'static str, args: Value| async move {
        mcp(
            &url,
            &token,
            &sid,
            "tools/call",
            json!({ "name": name, "arguments": args }),
        )
        .await
        .1["result"]["structuredContent"]
            .clone()
    };
    let note = json!({ "name": "customers", "text": "# Customers\n- Acme wants drafts by Friday\n", "why": "Said twice." });
    let waiting = call(url.clone(), token.clone(), sid.clone(), "note_save", note).await;
    assert_eq!(waiting["status"], "pending", "{waiting}");
    let proposal = waiting["approval_id"].as_str().unwrap();
    let (status, decided) = send(
        Method::POST,
        &format!("/v1/approvals/{proposal}/decide"),
        &session,
        Some(json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    let memory = folder.join("Agents/Ben/Memory");
    assert!(
        std::fs::read_to_string(memory.join("customers.md"))
            .unwrap()
            .contains("Acme wants drafts by Friday (")
    );
    send(Method::POST, &format!("/v1/runs/{first}/stop"), key, None).await;
    wait_run(addr, key, &first, |r| r["status"] == "ended").await;
    let (_, episodes) = send(
        Method::GET,
        &format!("/v1/agents/{ben}/memory?kind=episode"),
        key,
        None,
    )
    .await;
    assert_eq!(
        episodes["records"].as_array().unwrap().len(),
        1,
        "the pass writes none: {episodes}"
    );
    assert_eq!(
        runtime::memory_pass::ask_all(&pool).await.unwrap().0,
        0,
        "once a day, and a pass is no work"
    );

    // A day later, after more work, with leave to go ahead: done at once.
    set(settings("Help.", true)).await;
    let work = ask_run(addr, key, &ben, "Answer Acme's question about prices.").await;
    wait_run(addr, key, &work, |r| r["status"] == "ended").await;
    pool.get()
        .await
        .unwrap()
        .execute(
            "UPDATE agent_runtime.memory_passes SET last_at = now() - interval '25 hours'",
            &[],
        )
        .await
        .unwrap();
    set(settings("Help; hang on in each run.", true)).await;
    assert_eq!(runtime::memory_pass::ask_all(&pool).await.unwrap().0, 1);
    let second = pass_run(0).await;
    assert_ne!(second, first);
    let run = wait_run(addr, key, &second, |r| r["session_id"].is_string()).await;
    let sid = run["session_id"].as_str().unwrap().to_string();
    let service = fake.manifest(&sid)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    let note = json!({ "name": "prices", "text": "# Prices\n- Acme pays per seat\n" });
    let done = call(url.clone(), token.clone(), sid.clone(), "note_save", note).await;
    assert_eq!(done["path"], "Agents/Ben/Memory/prices.md", "{done}");
    let gone = call(
        url.clone(),
        token.clone(),
        sid.clone(),
        "note_forget",
        json!({ "name": "customers", "why": "Acme left." }),
    )
    .await;
    assert_eq!(
        gone["path"], "Agents/Ben/Memory/Put aside/customers.md",
        "{gone}"
    );
    assert!(memory.join("Put aside/customers.md").exists());
    let about = call(
        url,
        token,
        sid,
        "project_notes_set",
        json!({ "text": "Rosa sells prints." }),
    )
    .await;
    assert_eq!(
        about["status"], "pending",
        "About you always waits: {about}"
    );
}

/// RFC 0034 step 5: before a conversation's oldest exchanges are folded,
/// the agent gets one quiet turn, given those exchanges and the tools to
/// keep what matters; it leaves no episode.
#[tokio::test]
async fn a_quiet_turn_comes_before_folding() {
    let fake = common::Fake::start().await;
    let d = desk(&fake).await;
    let (addr, key) = (d.s.addr.as_str(), d.s.key.as_str());
    for n in 1..=7 {
        let run = ask_labelled(
            addr,
            key,
            &d.ben,
            &format!("Message {n}."),
            &["thread:long"],
        )
        .await;
        wait_run(addr, key, &run, |r| r["status"] == "ended").await;
    }
    let saves = d.get("/v1/runs?label=save:long").await;
    let save = saves["runs"][0]["id"]
        .as_str()
        .expect("a quiet turn")
        .to_string();
    let ended = wait_run(addr, key, &save, |r| r["status"] == "ended").await;
    let asked = fake.prompt(ended["session_id"].as_str().unwrap());
    assert!(asked.contains("about to be shortened"), "{asked}");
    assert!(asked.contains("Asked: Message 1."), "{asked}");
    let episodes = d
        .get(&format!(
            "/v1/agents/{}/memory?kind=episode&q=shortened",
            d.ben
        ))
        .await;
    assert_eq!(
        episodes["records"].as_array().unwrap().len(),
        0,
        "{episodes}"
    );
}

/// RFC 0034 step 5: an agent's memory is taken out, its core notes and
/// notes, and brought into another agent as a person's saves; a bad path
/// writes nothing.
#[tokio::test]
async fn memory_is_taken_out_and_brought_in() {
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;
    let folder = st.socket.parent().unwrap().join("user/Files");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(&folder).unwrap();
    let (_, me) = send(Method::GET, "/v1/project", key, None).await;
    let project = me["id"].as_str().unwrap().to_string();
    {
        let pool = pool(&st.url).unwrap();
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        runtime::mcp::add_program(
            &tx,
            &Actor::owner(),
            &project,
            "kb",
            "Files",
            "documents",
            &runtime::mcp::Program {
                command: vec!["fella-fs".into()],
                env: Vec::new(),
                read: Vec::new(),
                change: vec![folder.to_string_lossy().into()],
                network: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    send(
        Method::PUT,
        "/v1/knowledge",
        &session,
        Some(json!({ "place": "kb" })),
    )
    .await;
    let ben = agent_on(addr, key, &fake, 5.0).await;
    send(
        Method::PUT,
        &format!("/v1/agents/{ben}/core-notes"),
        &session,
        Some(json!({ "text": "Short answers." })),
    )
    .await;
    for (path, text) in [
        ("Agents/Ben/Memory/customers.md", "# Customers\n- Acme\n"),
        ("Agents/Ben/Memory/Put aside/old.md", "# Old\n"),
    ] {
        let (status, _) = send(
            Method::PUT,
            "/v1/files/text",
            key,
            Some(json!({ "path": path, "text": text })),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
    }
    let (status, out) = send(
        Method::GET,
        &format!("/v1/agents/{ben}/memory/export"),
        key,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{out}");
    assert_eq!(out["profile"], "Short answers.");
    assert_eq!(
        out["files"],
        json!([
            { "path": "Put aside/old.md", "text": "# Old\n" },
            { "path": "customers.md", "text": "# Customers\n- Acme\n" },
        ])
    );

    // Into a second agent, by a person only.
    let (_, cleo) = send(
        Method::POST,
        "/v1/members",
        key,
        Some(json!({ "kind": "agent", "name": "Cleo" })),
    )
    .await;
    let cleo = cleo["id"].as_str().unwrap().to_string();
    let profile = send(Method::GET, &format!("/v1/agents/{ben}"), key, None)
        .await
        .1["settings"]["profile_id"]
        .clone();
    let (status, _) = send(
        Method::PUT,
        &format!("/v1/agents/{cleo}/settings"),
        key,
        Some(
            json!({ "instructions": "Help.", "profile_id": profile, "model": "qwen2.5:7b",
                     "daily_budget_usd": 5.0 }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let path = format!("/v1/agents/{cleo}/memory/import");
    let (status, _) = send(Method::POST, &path, key, Some(out.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's, never a key's");
    let bad = json!({ "files": [{ "path": "../escape.md", "text": "x" }, { "path": "fine.md", "text": "y" }] });
    let (status, _) = send(Method::POST, &path, &session, Some(bad)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        !folder.join("Agents/Cleo/Memory/fine.md").exists(),
        "nothing written"
    );
    let (status, brought) = send(Method::POST, &path, &session, Some(out)).await;
    assert_eq!(status, StatusCode::OK, "{brought}");
    assert_eq!(brought["notes"], 2);
    assert_eq!(
        std::fs::read_to_string(folder.join("Agents/Cleo/Memory/customers.md")).unwrap(),
        "# Customers\n- Acme\n"
    );
    let (_, notes) = send(
        Method::GET,
        &format!("/v1/agents/{cleo}/core-notes"),
        key,
        None,
    )
    .await;
    assert_eq!(notes["text"], "Short answers.");
}

/// RFC 0034 step 5: a room quiet after new messages gets a short account
/// written by its lead into the project's files, once; new messages ask
/// for another.
#[tokio::test]
async fn a_quiet_room_is_summed_up_in_the_files() {
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let folder = st.socket.parent().unwrap().join("user/Files");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(&folder).unwrap();
    let project = http()
        .get(format!("{addr}/v1/project"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let pool = pool(&st.url).unwrap();
    {
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        runtime::mcp::add_program(
            &tx,
            &Actor::owner(),
            &project,
            "kb",
            "Files",
            "documents",
            &runtime::mcp::Program {
                command: vec!["fella-fs".into()],
                env: Vec::new(),
                read: Vec::new(),
                change: vec![folder.to_string_lossy().into()],
                network: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    http()
        .put(format!("{addr}/v1/knowledge"))
        .bearer_auth(&session)
        .json(&json!({ "place": "kb" }))
        .send()
        .await
        .unwrap();
    let ben = agent_on(addr, key, &fake, 5.0).await;
    let room: Value = http()
        .post(format!("{addr}/v1/rooms"))
        .bearer_auth(&session)
        .json(&json!({ "title": "Launch / week 1", "agents": [ben], "lead": ben }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let id = room["id"].as_str().unwrap().to_string();
    http()
        .post(format!("{addr}/v1/rooms/{id}/posts"))
        .bearer_auth(&session)
        .json(&json!({ "text": "We ship on Friday." }))
        .send()
        .await
        .unwrap();
    let store = agent_post::store::Store::open(&agent_post::store::in_schema(&st.url))
        .await
        .unwrap();
    let broker = runtime::broker::Client::new(&st.socket).unwrap();
    let now = chrono::Duration::zero();
    // Ben answers the room first; then it is quiet.
    let label = format!("room:{id}");
    for _ in 0..200 {
        let runs: Value = http()
            .get(format!("{addr}/v1/runs?label={label}"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if runs["runs"]
            .as_array()
            .is_some_and(|r| r.iter().any(|r| r["status"] == "ended"))
        {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let (asked, failed) = runtime::rooms::summarise_quiet(&store, &pool, &broker, now)
        .await
        .unwrap();
    assert_eq!((asked, failed.len()), (1, 0), "{failed:?}");
    let summaries: Value = http()
        .get(format!("{addr}/v1/runs?label=room-summary:{id}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let run = summaries["runs"][0]["id"].as_str().unwrap().to_string();
    let ended = wait_run(addr, key, &run, |r| r["status"] == "ended").await;
    assert_eq!(ended["agent_id"], ben.as_str(), "its lead writes it");
    let asked_for = fake.prompt(ended["session_id"].as_str().unwrap());
    assert!(
        asked_for.contains("Rosa: We ship on Friday."),
        "{asked_for}"
    );
    // The next look writes it, and asks for nothing new.
    let (asked, _) = runtime::rooms::summarise_quiet(&store, &pool, &broker, now)
        .await
        .unwrap();
    assert_eq!(asked, 0);
    let written = std::fs::read_to_string(folder.join("Shared/Room - Launch - week 1.md")).unwrap();
    assert!(written.contains("# Launch - week 1"), "{written}");
}

/// An agent's skills (RFC 0040): named in its settings, read from the
/// project's `Skills/` folder when its run starts, given to its session
/// with their sizes and digests, fetched with the run's inputs token and
/// recorded without their words. A skill with no `SKILL.md` ends the run
/// before a session is asked for.
#[tokio::test]
async fn an_agents_skills_are_given_to_its_runs() {
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let folder = st.socket.parent().unwrap().join("user/Files");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(&folder).unwrap();
    let project = http()
        .get(format!("{addr}/v1/project"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    {
        let pool = pool(&st.url).unwrap();
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        runtime::mcp::add_program(
            &tx,
            &Actor::owner(),
            &project,
            "files",
            "Files",
            "documents",
            &runtime::mcp::Program {
                command: vec!["fella-fs".into()],
                env: Vec::new(),
                read: Vec::new(),
                change: vec![folder.to_string_lossy().into()],
                network: false,
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
    let status = http()
        .put(format!("{addr}/v1/knowledge"))
        .bearer_auth(&session)
        .json(&json!({ "place": "files" }))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, StatusCode::OK);
    let save = |path: &str, words: &str| {
        http()
            .put(format!("{addr}/v1/files/text"))
            .bearer_auth(session.to_string())
            .json(&json!({ "path": path, "text": words }))
            .send()
    };
    const SKILL: &str = "---\nname: brand-voice\ndescription: How we write posts.\n---\nShort.\n";
    for (path, words) in [
        ("Skills/brand-voice/SKILL.md", SKILL),
        ("Skills/brand-voice/examples.md", "# Examples\nOne.\n"),
        ("Skills/plain-notes/notes.md", "# No skill file here\n"),
    ] {
        let r = save(path, words).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK, "{}", r.text().await.unwrap());
    }
    // Saved again, so a version is kept under .versions/: never given.
    save("Skills/brand-voice/SKILL.md", SKILL).await.unwrap();

    let agent = agent_on(addr, key, &fake, 5.0).await;
    let settings = |skills: Value| {
        let url = format!("{addr}/v1/agents/{agent}/settings");
        async move {
            let current = http()
                .get(url.replace("/settings", ""))
                .bearer_auth(key)
                .send()
                .await
                .unwrap()
                .json::<Value>()
                .await
                .unwrap();
            let mut s = current["settings"].clone();
            s["skills"] = skills;
            let r = http()
                .put(url)
                .bearer_auth(key)
                .json(&s)
                .send()
                .await
                .unwrap();
            (r.status(), r.json::<Value>().await.unwrap())
        }
    };
    let (status, why) = settings(json!(["Brand Voice"])).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    assert!(why.to_string().contains("not a skill's name"), "{why}");
    let (status, saved) = settings(json!(["brand-voice"])).await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    // A run: its manifest names each file under /skills.
    let run_id = ask_run(addr, key, &agent, "Write a post; hang on.").await;
    let run = wait_run(addr, key, &run_id, |r| r["session_id"].is_string()).await;
    let manifest = fake.manifest(run["session_id"].as_str().unwrap());
    let skills = &manifest["skills"];
    let files = skills["files"].as_array().unwrap();
    let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(
        paths,
        ["brand-voice/SKILL.md", "brand-voice/examples.md"],
        "{skills}"
    );
    let first = &files[0];
    assert_eq!(first["bytes"], SKILL.len());
    let url = first["url"].as_str().unwrap();
    assert!(
        url.ends_with(&format!("/v1/runs/{run_id}/skills/0")),
        "{url}"
    );

    // Fetched with the run's token alone; a place it has not is not found.
    let token = skills["token"].as_str().unwrap();
    let got = http().get(url).bearer_auth(token).send().await.unwrap();
    assert_eq!(got.status(), StatusCode::OK);
    assert_eq!(got.bytes().await.unwrap().as_ref(), SKILL.as_bytes());
    let r = http().get(url).bearer_auth(key).send().await.unwrap();
    assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
    let r = http()
        .get(url.replace("/skills/0", "/skills/2"))
        .bearer_auth(token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);

    // Recorded: which files, never their words.
    let audit: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let given = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "run.skills_given" && e["target_id"] == run_id.as_str())
        .unwrap_or_else(|| panic!("no run.skills_given: {audit}"));
    let data = given["data"].to_string();
    assert!(data.contains("brand-voice/SKILL.md"), "{data}");
    assert!(!data.contains("Short."), "the words were recorded: {data}");

    // A skill with no SKILL.md: the run ends before a session, saying why.
    let (status, _) = settings(json!(["plain-notes"])).await;
    assert_eq!(status, StatusCode::OK);
    let run_id = ask_run(addr, key, &agent, "Write another.").await;
    let run = wait_run(addr, key, &run_id, |r| r["status"] == "ended").await;
    assert_eq!(run["outcome"], "failed", "{run}");
    assert!(run["session_id"].is_null(), "{run}");
    assert!(
        run.to_string()
            .contains("plain-notes has no Skills/plain-notes/SKILL.md"),
        "{run}"
    );
}

/// A project's skill library (RFC 0052): a skill saved as versions that
/// never change, the same files again making none; a run given the
/// library's version with no file store, fetching the version it started
/// with after a newer one is saved; recorded without its words; removal
/// refused while an agent names it, then kept as history.
#[tokio::test]
async fn a_skill_in_the_library_is_given_to_runs_by_version() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());
    const SKILL: &str =
        "---\nname: source-check\ndescription: How a fact is checked.\n---\nTwo sources.\n";
    let put = |body: Value| {
        http()
            .put(format!("{addr}/v1/skills/source-check"))
            .bearer_auth(key)
            .json(&body)
            .send()
    };
    let first = json!({
        "files": [
            { "path": "SKILL.md", "text": SKILL },
            { "path": "examples/one.md", "base64": "IyBPbmUK" },
        ],
        "source": "catalog:source-check@1.0.0",
    });
    let r = put(first.clone()).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let saved: Value = r.json().await.unwrap();
    assert_eq!(saved["version"], 1, "{saved}");
    assert_eq!(saved["unchanged"], false);
    assert_eq!(saved["files"][0]["path"], "SKILL.md");
    assert_eq!(saved["files"][1]["bytes"], 6, "{saved}");

    // The same again makes no version; a stale expectation is refused.
    let r = put(first.clone()).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let again: Value = r.json().await.unwrap();
    assert_eq!(
        (again["version"].clone(), again["unchanged"].clone()),
        (json!(1), json!(true))
    );
    let mut stale = first.clone();
    stale["expect_version"] = json!(0);
    assert_eq!(put(stale).await.unwrap().status(), StatusCode::CONFLICT);
    let r = put(json!({ "files": [{ "path": "../notes.md", "text": "x" }] }))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let why = r.text().await.unwrap();
    assert!(
        why.contains("holds a SKILL.md") && why.contains("not a path"),
        "{why}"
    );

    // An agent naming it: its run is given version 1, with no file store.
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let settings = |skills: Value| {
        let url = format!("{addr}/v1/agents/{agent}/settings");
        async move {
            let current: Value = http()
                .get(url.replace("/settings", ""))
                .bearer_auth(key)
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            let mut s = current["settings"].clone();
            s["skills"] = skills;
            http()
                .put(url)
                .bearer_auth(key)
                .json(&s)
                .send()
                .await
                .unwrap()
                .status()
        }
    };
    assert_eq!(settings(json!(["source-check"])).await, StatusCode::OK);
    let run_id = ask_run(addr, key, &agent, "Check this; hang on.").await;
    let run = wait_run(addr, key, &run_id, |r| r["session_id"].is_string()).await;
    let manifest = fake.manifest(run["session_id"].as_str().unwrap());
    let files = manifest["skills"]["files"].as_array().unwrap().clone();
    let paths: Vec<&str> = files.iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(
        paths,
        ["source-check/SKILL.md", "source-check/examples/one.md"]
    );
    let token = manifest["skills"]["token"].as_str().unwrap().to_string();
    let fetch = |n: usize| {
        let url = files[n]["url"].as_str().unwrap().to_string();
        let token = token.clone();
        async move {
            let r = http().get(url).bearer_auth(token).send().await.unwrap();
            assert_eq!(r.status(), StatusCode::OK);
            r.bytes().await.unwrap().to_vec()
        }
    };
    assert_eq!(fetch(1).await, b"# One\n");

    // A newer version while it runs: the run keeps the one it started with.
    let mut newer = first.clone();
    newer["files"][0]["text"] = json!(SKILL.replace("Two sources.", "Three sources."));
    newer["expect_version"] = json!(1);
    let r = put(newer).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    assert_eq!(r.json::<Value>().await.unwrap()["version"], 2);
    assert_eq!(fetch(0).await, SKILL.as_bytes());

    let audit: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let events = audit["events"].as_array().unwrap();
    let given = events
        .iter()
        .find(|e| e["action"] == "run.skills_given" && e["target_id"] == run_id.as_str())
        .unwrap_or_else(|| panic!("no run.skills_given: {audit}"));
    assert_eq!(
        given["data"]["from"],
        json!([{ "name": "source-check", "from": "library", "version": 1 }]),
        "{given}"
    );
    let saves = events
        .iter()
        .filter(|e| e["action"] == "skill.saved")
        .count();
    assert_eq!(saves, 2);
    assert!(
        !audit.to_string().contains("Two sources."),
        "the words were recorded"
    );

    // Listed and read, now and before.
    let list: Value = http()
        .get(format!("{addr}/v1/skills"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list["skills"][0]["version"], 2, "{list}");
    assert_eq!(list["skills"][0]["files"], 2, "{list}");
    // The agents naming it, listed and on every version (RFC 0064).
    assert_eq!(
        list["skills"][0]["agents"][0]["id"],
        agent.as_str(),
        "{list}"
    );
    assert_eq!(list["skills"][0]["agents"].as_array().unwrap().len(), 1);
    let get = |q: &str| {
        http()
            .get(format!("{addr}/v1/skills/source-check{q}"))
            .bearer_auth(key)
            .send()
    };
    let v1: Value = get("?version=1").await.unwrap().json().await.unwrap();
    assert_eq!(v1["version"], 1);
    assert_eq!(v1["agents"][0]["id"], agent.as_str(), "{v1}");

    // Removed only once no agent names it; history stays.
    let remove = || {
        http()
            .delete(format!("{addr}/v1/skills/source-check"))
            .bearer_auth(key)
            .send()
    };
    let r = remove().await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert!(
        r.text()
            .await
            .unwrap()
            .contains("change their skills first")
    );
    assert_eq!(settings(json!([])).await, StatusCode::OK);
    let now: Value = get("").await.unwrap().json().await.unwrap();
    assert_eq!(now["agents"], json!([]), "no agent names it now");
    assert_eq!(remove().await.unwrap().status(), StatusCode::NO_CONTENT);
    assert_eq!(get("").await.unwrap().status(), StatusCode::NOT_FOUND);
    assert_eq!(get("?version=2").await.unwrap().status(), StatusCode::OK);

    // A skill in neither home: the run ends before a session, saying why.
    assert_eq!(settings(json!(["source-check"])).await, StatusCode::OK);
    let run_id = ask_run(addr, key, &agent, "Check again.").await;
    let run = wait_run(addr, key, &run_id, |r| r["status"] == "ended").await;
    assert_eq!(run["outcome"], "failed", "{run}");
    assert!(run["session_id"].is_null(), "{run}");
    assert!(
        run["reason"]
            .as_str()
            .unwrap()
            .starts_with("giving its skills"),
        "{run}"
    );
}

/// A `.tar.gz` of `files`, wrapped in one folder as a repository's
/// archive is.
fn tar_gz(files: &[(&str, &str)]) -> Vec<u8> {
    let mut builder = tar::Builder::new(Vec::new());
    for (path, text) in files {
        let mut h = tar::Header::new_gnu();
        h.set_size(text.len() as u64);
        h.set_mode(0o644);
        h.set_entry_type(tar::EntryType::Regular);
        builder
            .append_data(&mut h, format!("kit-abc/{path}"), text.as_bytes())
            .unwrap();
    }
    let tar = builder.into_inner().unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    std::io::Write::write_all(&mut gz, &tar).unwrap();
    gz.finish().unwrap()
}

/// The fingerprint of `files` as unpacked, with `paths` picked.
fn fingerprint(files: &[(&str, &str)], paths: &[&str]) -> String {
    let root = std::env::temp_dir().join(format!("plugin-test-{}-{}", std::process::id(), {
        static MADE: AtomicU64 = AtomicU64::new(0);
        MADE.fetch_add(1, Ordering::Relaxed)
    }));
    for (path, text) in files {
        let at = root.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
    let found = runtime::plugins::fingerprint_of(&root, &paths).unwrap();
    std::fs::remove_dir_all(&root).unwrap();
    found
}

/// A Tuff pack of one skill, at the top of its archive.
fn one_skill_pack(pack: &str, skill: &str) -> Vec<(String, String)> {
    let md = format!("---\nname: {skill}\ndescription: {skill} done well.\n---\nSay it plainly.\n");
    vec![
        (
            "tuff-pack.toml".into(),
            format!(
                "schema = 1\nname = \"{pack}\"\nversion = \"1.0.0\"\ndescription = \"One skill.\"\n\n[build]\ntargets = [\"open-agents\"]\n\n[[capabilities]]\npath = \"capabilities/{skill}\"\n"
            ),
        ),
        (
            format!("capabilities/{skill}/tuff.toml"),
            format!(
                "id = \"{skill}\"\nversion = \"1.0.0\"\ntype = \"skill\"\ndescription = \"{skill}\"\nfiles = [\"SKILL.md\"]\n"
            ),
        ),
        (format!("capabilities/{skill}/SKILL.md"), md),
    ]
}

/// A project's plugins (RFC 0053), step 1: a plugin picked from a
/// repository's archive is planned, refused when its fingerprint differs,
/// applied by its plan's fingerprint and not again; its skills are library
/// skills from the plugin, given to a run and refused a hand edit; a plan
/// made stale by another install comes back changed; names in use are
/// refused.
#[tokio::test]
async fn a_plugin_from_an_archive_is_planned_then_applied_by_its_fingerprint() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());

    // The repository: two skills among other files, and two packs.
    let repo: Vec<(&str, &str)> = vec![
        ("README.md", "A kit.\n"),
        (
            "skills/reply-well/SKILL.md",
            "---\nname: reply-well\ndescription: Replying to a ticket well.\n---\nThank, answer, offer.\n",
        ),
        ("skills/reply-well/examples/one.md", "# One\n"),
        (
            "skills/close-ticket/SKILL.md",
            "---\nname: close-ticket\ndescription: Closing a ticket.\n---\nSay what was done.\n",
        ),
        ("skills/other/SKILL.md", "Not picked.\n"),
    ];
    let packs: Vec<Vec<(String, String)>> = vec![
        one_skill_pack("acme/kit-one", "first-reply"),
        one_skill_pack("acme/kit-two", "second-reply"),
    ];
    let pack_files = |i: usize| -> Vec<(&str, &str)> {
        packs[i]
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect()
    };
    let (repo_gz, one_gz, two_gz) = (
        tar_gz(&repo),
        tar_gz(&pack_files(0)),
        tar_gz(&pack_files(1)),
    );
    let archives = axum::Router::new()
        .route(
            "/repo.tar.gz",
            axum::routing::get(move || {
                let b = repo_gz.clone();
                async move { b }
            }),
        )
        .route(
            "/one.tar.gz",
            axum::routing::get(move || {
                let b = one_gz.clone();
                async move { b }
            }),
        )
        .route(
            "/two.tar.gz",
            axum::routing::get(move || {
                let b = two_gz.clone();
                async move { b }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let files_at = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, archives).await.unwrap() });

    let picked = ["skills/reply-well", "skills/close-ticket"];
    let plan = |source: Value, name: Option<&str>| {
        let mut body = json!({ "op": "install", "source": source, "trusted": true });
        if let Some(n) = name {
            body["name"] = json!(n);
        }
        http()
            .post(format!("{addr}/v1/plugins/plans"))
            .bearer_auth(key)
            .json(&body)
            .send()
    };
    let replies = |fingerprint: &str| {
        json!({ "archive": {
            "url": format!("{files_at}/repo.tar.gz"),
            "fingerprint": fingerprint,
            "paths": picked,
            "version": "1.0.0",
            "about": "Replying to tickets.",
        } })
    };

    // A download that is not the one checked is refused.
    let wrong = format!("sha256:{}", "0".repeat(64));
    let r = plan(replies(&wrong), Some("ticket-replies")).await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    assert!(r.text().await.unwrap().contains("fingerprint differs"));

    // The plan: two new skills, nothing installed yet.
    let checked = fingerprint(&repo, &picked);
    let r = plan(replies(&checked), Some("ticket-replies"))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let shown: Value = r.json().await.unwrap();
    assert_eq!(shown["op"], "install", "{shown}");
    assert_eq!(shown["pack"], "plugin/ticket-replies", "{shown}");
    assert_eq!(shown["version"], "1.0.0");
    assert_eq!(shown["trusted"], true);
    let mut skills: Vec<(String, String)> = shown["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap().to_string(),
                s["change"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    skills.sort();
    assert_eq!(
        skills,
        [
            ("close-ticket".to_string(), "new".to_string()),
            ("reply-well".to_string(), "new".to_string())
        ]
    );
    let listed = |path: &'static str| async move {
        http()
            .get(format!("{addr}{path}"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap()
    };
    assert_eq!(listed("/v1/skills").await["skills"], json!([]));
    assert_eq!(listed("/v1/plugins").await["plugins"], json!([]));

    // Applied only by its own fingerprint, and only once.
    let apply = |id: &str, fingerprint: &str| {
        http()
            .post(format!("{addr}/v1/plugins/plans/{id}/apply"))
            .bearer_auth(key)
            .json(&json!({ "fingerprint": fingerprint }))
            .send()
    };
    let id = shown["id"].as_str().unwrap();
    let fp = shown["fingerprint"].as_str().unwrap();
    assert_eq!(
        apply(id, "sha256:other").await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    let r = apply(id, fp).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plugin: Value = r.json().await.unwrap();
    assert_eq!(plugin["name"], "ticket-replies", "{plugin}");
    assert_eq!(plugin["fingerprint"], checked.as_str());
    assert_eq!(plugin["trusted"], true);
    assert_eq!(plugin["skills"].as_array().unwrap().len(), 2, "{plugin}");
    let r = apply(id, fp).await.unwrap();
    assert_eq!(r.status(), StatusCode::GONE);

    // Its skills are the library's, from the plugin, and not for editing.
    let library = listed("/v1/skills").await;
    let names: Vec<&str> = library["skills"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            assert_eq!(s["source"], "plugin:ticket-replies@1.0.0", "{s}");
            s["name"].as_str().unwrap()
        })
        .collect();
    assert_eq!(names, ["close-ticket", "reply-well"]);
    let reply_well = listed("/v1/skills/reply-well").await;
    let paths: Vec<&str> = reply_well["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert!(
        paths.contains(&"SKILL.md") && paths.contains(&"examples/one.md"),
        "{reply_well}"
    );
    let r = http()
        .put(format!("{addr}/v1/skills/reply-well"))
        .bearer_auth(key)
        .json(&json!({ "files": [{ "path": "SKILL.md", "text": "Mine now." }] }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert!(r.text().await.unwrap().contains("plugin_owned"));
    let r = http()
        .delete(format!("{addr}/v1/skills/reply-well"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert_eq!(
        listed("/v1/plugins/ticket-replies").await["version"],
        "1.0.0"
    );

    // Installing it again, or another plugin with its skills, is refused.
    let r = plan(replies(&checked), Some("ticket-replies"))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    let r = plan(replies(&checked), Some("more-replies")).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert!(r.text().await.unwrap().contains("reply-well"));

    // A run of an agent naming one is given the library's version.
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let url = format!("{addr}/v1/agents/{agent}/settings");
    let current = listed_agent(addr, key, &agent).await;
    let mut s = current["settings"].clone();
    s["skills"] = json!(["reply-well"]);
    let r = http()
        .put(url)
        .bearer_auth(key)
        .json(&s)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let run_id = ask_run(addr, key, &agent, "Reply to this; hang on.").await;
    wait_run(addr, key, &run_id, |r| r["session_id"].is_string()).await;
    let audit = listed("/v1/audit?limit=200").await;
    let events = audit["events"].as_array().unwrap();
    let given = events
        .iter()
        .find(|e| e["action"] == "run.skills_given" && e["target_id"] == run_id.as_str())
        .unwrap_or_else(|| panic!("no run.skills_given: {audit}"));
    assert_eq!(given["data"]["from"][0]["from"], "library", "{given}");
    let installed = events
        .iter()
        .find(|e| e["action"] == "plugin.installed")
        .unwrap_or_else(|| panic!("no plugin.installed: {audit}"));
    assert_eq!(installed["data"]["fingerprint"], checked.as_str());
    assert!(events.iter().any(|e| e["action"] == "plugin.planned"));

    // Two plans made together: once one is applied, the other is a
    // different change, and comes back to be shown again.
    let pack = |n: &str, i: usize| {
        json!({ "archive": {
            "url": format!("{files_at}/{n}.tar.gz"),
            "fingerprint": fingerprint(&pack_files(i), &[]),
        } })
    };
    let one: Value = plan(pack("one", 0), None)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let two: Value = plan(pack("two", 1), None)
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(one["name"], "kit-one", "{one}");
    let r = apply(
        one["id"].as_str().unwrap(),
        one["fingerprint"].as_str().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let r = apply(
        two["id"].as_str().unwrap(),
        two["fingerprint"].as_str().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    let changed: Value = r.json().await.unwrap();
    assert_eq!(changed["error"]["code"], "changed", "{changed}");
    assert_ne!(changed["plan"]["id"], two["id"]);
    let r = apply(
        two["id"].as_str().unwrap(),
        two["fingerprint"].as_str().unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(r.status(), StatusCode::GONE);
}

/// A project's plugins (RFC 0053), step 2: an update with no new source
/// changes nothing; one to a new release changes a skill, adds one and
/// takes one away, refused while an agent names the one it takes; a
/// removal is refused the same way, then takes every skill away and the
/// skill is the project's to save again.
#[tokio::test]
async fn a_plugin_is_updated_and_removed_by_plans() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());
    let reply = |words: &str| {
        format!("---\nname: reply-well\ndescription: Replying to a ticket well.\n---\n{words}\n")
    };
    let (v1_reply, v2_reply) = (
        reply("Thank, answer, offer."),
        reply("Thank, answer, offer, sign."),
    );
    let v1: Vec<(&str, &str)> = vec![
        ("skills/reply-well/SKILL.md", &v1_reply),
        ("skills/close-ticket/SKILL.md", "Say what was done.\n"),
    ];
    let v2: Vec<(&str, &str)> = vec![
        ("skills/reply-well/SKILL.md", &v2_reply),
        ("skills/follow-up/SKILL.md", "Ask a week later.\n"),
    ];
    let (v1_gz, v2_gz) = (tar_gz(&v1), tar_gz(&v2));
    let archives = axum::Router::new()
        .route(
            "/v1.tar.gz",
            axum::routing::get(move || {
                let b = v1_gz.clone();
                async move { b }
            }),
        )
        .route(
            "/v2.tar.gz",
            axum::routing::get(move || {
                let b = v2_gz.clone();
                async move { b }
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let files_at = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, archives).await.unwrap() });

    let source = |release: &str, files: &[(&str, &str)], paths: &[&str], version: &str| {
        json!({ "archive": {
            "url": format!("{files_at}/{release}.tar.gz"),
            "fingerprint": fingerprint(files, paths),
            "paths": paths,
            "version": version,
        } })
    };
    let ask = |body: Value| {
        http()
            .post(format!("{addr}/v1/plugins/plans"))
            .bearer_auth(key)
            .json(&body)
            .send()
    };
    let apply = |plan: &Value| {
        http()
            .post(format!(
                "{addr}/v1/plugins/plans/{}/apply",
                plan["id"].as_str().unwrap()
            ))
            .bearer_auth(key)
            .json(&json!({ "fingerprint": plan["fingerprint"] }))
            .send()
    };
    let get = |path: String| async move {
        http()
            .get(format!("{addr}{path}"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
    };
    let changes = |plan: &Value| -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = plan["skills"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| {
                (
                    s["name"].as_str().unwrap().to_string(),
                    s["change"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        out.sort();
        out
    };

    // Installed at 1.0.0.
    let first = source(
        "v1",
        &v1,
        &["skills/reply-well", "skills/close-ticket"],
        "1.0.0",
    );
    let r = ask(json!({ "op": "install", "name": "ticket-replies", "source": first }))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plan: Value = r.json().await.unwrap();
    assert_eq!(apply(&plan).await.unwrap().status(), StatusCode::CREATED);

    // No new source: nothing to plan; the same source again neither.
    for body in [
        json!({ "op": "update", "name": "ticket-replies" }),
        json!({ "op": "update", "name": "ticket-replies", "source": first }),
    ] {
        let r = ask(body).await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let same: Value = r.json().await.unwrap();
        assert_eq!(same["unchanged"], true, "{same}");
        assert_eq!(same["plugin"]["version"], "1.0.0");
    }
    let r = ask(json!({ "op": "update", "name": "no-such" }))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);

    // 1.1.0 takes close-ticket away: refused while an agent names it.
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let skills_of_agent = |skills: Value| {
        let agent = agent.clone();
        async move {
            let mut s = listed_agent(addr, key, &agent).await["settings"].clone();
            s["skills"] = skills;
            http()
                .put(format!("{addr}/v1/agents/{agent}/settings"))
                .bearer_auth(key)
                .json(&s)
                .send()
                .await
                .unwrap()
                .status()
        }
    };
    assert_eq!(
        skills_of_agent(json!(["close-ticket", "reply-well"])).await,
        StatusCode::OK
    );
    let second = source(
        "v2",
        &v2,
        &["skills/reply-well", "skills/follow-up"],
        "1.1.0",
    );
    let update =
        json!({ "op": "update", "name": "ticket-replies", "source": second, "trusted": true });
    let r = ask(update.clone()).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert!(r.text().await.unwrap().contains("(close-ticket)"));
    assert_eq!(skills_of_agent(json!(["reply-well"])).await, StatusCode::OK);
    let r = ask(update).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plan: Value = r.json().await.unwrap();
    assert_eq!(plan["op"], "update", "{plan}");
    assert_eq!(
        (plan["from_version"].clone(), plan["version"].clone()),
        (json!("1.0.0"), json!("1.1.0"))
    );
    assert_eq!(
        changes(&plan),
        [
            ("close-ticket".to_string(), "removed".to_string()),
            ("follow-up".to_string(), "new".to_string()),
            ("reply-well".to_string(), "changed".to_string()),
        ]
    );
    let r = apply(&plan).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let plugin: Value = r.json().await.unwrap();
    assert_eq!(plugin["version"], "1.1.0", "{plugin}");
    assert_eq!(plugin["skills"], json!(["follow-up", "reply-well"]));
    assert_eq!(plugin["trusted"], true);
    let reply_well: Value = get("/v1/skills/reply-well".into())
        .await
        .json()
        .await
        .unwrap();
    assert_eq!(reply_well["version"], 2, "{reply_well}");
    assert_eq!(reply_well["source"], "plugin:ticket-replies@1.1.0");
    assert_eq!(
        get("/v1/skills/close-ticket".into()).await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get("/v1/skills/follow-up".into()).await.status(),
        StatusCode::OK
    );

    // A removal takes only the name, and waits until no agent names a skill.
    let r = ask(json!({ "op": "remove", "name": "ticket-replies", "source": second }))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let remove = json!({ "op": "remove", "name": "ticket-replies" });
    let r = ask(remove.clone()).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert!(r.text().await.unwrap().contains("(reply-well)"));
    assert_eq!(skills_of_agent(json!([])).await, StatusCode::OK);
    let plan: Value = ask(remove).await.unwrap().json().await.unwrap();
    assert_eq!(
        changes(&plan),
        [
            ("follow-up".to_string(), "removed".to_string()),
            ("reply-well".to_string(), "removed".to_string()),
        ]
    );
    let r = apply(&plan).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(
        r.json::<Value>().await.unwrap(),
        json!({ "removed": "ticket-replies" })
    );
    assert_eq!(
        get("/v1/plugins/ticket-replies".into()).await.status(),
        StatusCode::NOT_FOUND
    );
    let library: Value = get("/v1/skills".into()).await.json().await.unwrap();
    assert_eq!(library["skills"], json!([]), "{library}");

    // The skill's name is the project's again.
    let r = http()
        .put(format!("{addr}/v1/skills/reply-well"))
        .bearer_auth(key)
        .json(&json!({ "files": [{ "path": "SKILL.md", "text": "Ours now." }] }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);

    // Recorded, with both releases.
    let audit: Value = get("/v1/audit?limit=200".into())
        .await
        .json()
        .await
        .unwrap();
    let events = audit["events"].as_array().unwrap();
    let updated = events
        .iter()
        .find(|e| e["action"] == "plugin.updated")
        .unwrap_or_else(|| panic!("no plugin.updated: {audit}"));
    assert_eq!(updated["data"]["from_version"], "1.0.0", "{updated}");
    assert_eq!(updated["data"]["skills_removed"], json!(["close-ticket"]));
    assert!(events.iter().any(|e| e["action"] == "plugin.removed"));
}

/// A project's plugins (RFC 0053), step 3: a skill from a plugin nobody
/// checked is outside content, so a run given it sends only through a
/// person, the proposal marked untrusted; trusting the plugin later is a
/// plan of its own, after which a run sends as any does.
#[tokio::test]
async fn an_untrusted_plugins_skills_are_outside_content() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());
    let files: Vec<(&str, &str)> = vec![(
        "skills/launch-notes/SKILL.md",
        "---\nname: launch-notes\ndescription: Writing launch notes.\n---\nShort.\n",
    )];
    let gz = tar_gz(&files);
    let archives = axum::Router::new().route(
        "/kit.tar.gz",
        axum::routing::get(move || {
            let b = gz.clone();
            async move { b }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let files_at = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, archives).await.unwrap() });
    let source = json!({ "archive": {
        "url": format!("{files_at}/kit.tar.gz"),
        "fingerprint": fingerprint(&files, &["skills/launch-notes"]),
        "paths": ["skills/launch-notes"],
        "version": "1.0.0",
    } });
    let ask = |body: Value| {
        http()
            .post(format!("{addr}/v1/plugins/plans"))
            .bearer_auth(key)
            .json(&body)
            .send()
    };
    let apply = |plan: Value| async move {
        http()
            .post(format!(
                "{addr}/v1/plugins/plans/{}/apply",
                plan["id"].as_str().unwrap()
            ))
            .bearer_auth(key)
            .json(&json!({ "fingerprint": plan["fingerprint"] }))
            .send()
            .await
            .unwrap()
    };

    // Installed as nobody checked it.
    let plan: Value = ask(json!({ "op": "install", "name": "launch-kit", "source": source }))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(plan["trusted"], false, "{plan}");
    assert_eq!(apply(plan).await.status(), StatusCode::CREATED);

    // An agent with its skill and a tool that sends.
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, done) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    let added = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(key)
        .json(&json!({ "name": "posts.send", "kind": "webhook", "url": app, "sends": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);
    let mut settings = listed_agent(addr, key, &agent).await["settings"].clone();
    settings["tools"] = json!(["posts.send"]);
    settings["skills"] = json!(["launch-notes"]);
    let r = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(key)
        .json(&settings)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let send = |task: &'static str| {
        let agent = agent.clone();
        let fake = &fake;
        async move {
            let run = ask_run(addr, key, &agent, task).await;
            let started = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
            let session = started["session_id"].as_str().unwrap().to_string();
            let service = fake.manifest(&session)["tools"]["services"][0].clone();
            let answer = mcp(
                service["url"].as_str().unwrap(),
                service["token"].as_str().unwrap(),
                &session,
                "tools/call",
                json!({ "name": "posts.send", "arguments": { "text": "Launch day" } }),
            )
            .await
            .1;
            (run, answer)
        }
    };

    // Its run's send waits for a person, marked untrusted.
    let (run, waiting) = send("hang around, writing notes").await;
    assert_eq!(
        waiting["result"]["structuredContent"]["status"], "pending",
        "{waiting}"
    );
    assert_eq!(done.load(Ordering::Relaxed), 0, "not done before a yes");
    let listed: Value = http()
        .get(format!("{addr}/v1/approvals?status=pending"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(listed["approvals"][0]["untrusted"], true, "{listed}");
    let audit: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let given = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "run.skills_given" && e["target_id"] == run.as_str())
        .unwrap_or_else(|| panic!("no run.skills_given: {audit}"));
    assert_eq!(
        given["data"]["untrusted"],
        json!(["launch-notes"]),
        "{given}"
    );

    // Trusting it is a plan of its own, with nothing for Tuff to do.
    let r = ask(json!({ "op": "update", "name": "launch-kit", "source": source }))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK, "the same trust: unchanged");
    let trust: Value = ask(
        json!({ "op": "update", "name": "launch-kit", "source": source,
                                    "trusted": true }),
    )
    .await
    .unwrap()
    .json()
    .await
    .unwrap();
    assert_eq!(trust["skills"], json!([]), "{trust}");
    assert_eq!(trust["trusted"], true);
    assert!(
        trust["notes"][0]
            .as_str()
            .unwrap()
            .contains("only its trust changes")
    );
    let r = apply(trust.clone()).await;
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.json::<Value>().await.unwrap()["trusted"], true);
    assert_eq!(apply(trust).await.status(), StatusCode::GONE);

    // Now its run sends as any run does.
    let (_, sent) = send("hang around, sending notes").await;
    assert_ne!(sent["result"]["isError"], true, "{sent}");
    assert_eq!(
        sent["result"]["structuredContent"]["status"].as_str(),
        None,
        "{sent}"
    );
    assert_eq!(done.load(Ordering::Relaxed), 1, "the send was done");
}

/// Runs `git` in `dir`, as a person with no settings of their own.
fn git_in(dir: &std::path::Path, args: &[&str]) {
    let out = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.com",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "tag.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A repository holding `files`, committed on `main`.
fn git_repo(files: &[(String, String)]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("plugin-repo-{}-{}", std::process::id(), {
        static MADE: AtomicU64 = AtomicU64::new(0);
        MADE.fetch_add(1, Ordering::Relaxed)
    }));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    git_in(&dir, &["init", "-q", "-b", "main"]);
    git_write(&dir, files, "first");
    dir
}

/// Writes `files` into the repository at `dir` and commits them.
fn git_write(dir: &std::path::Path, files: &[(String, String)], message: &str) {
    for (path, text) in files {
        let at = dir.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
    git_in(dir, &["add", "."]);
    git_in(dir, &["commit", "-q", "-m", message]);
}

/// A project's plugins (RFC 0053), step 4: a plugin from a git
/// repository, at its newest release tag when no ref is given; an update
/// looks the repository up again, unchanged at the same commit and moving
/// to a newer tag; a branch that moved between the plan and its apply
/// comes back changed; a repository's plugin is never trusted.
#[tokio::test]
async fn a_plugin_from_a_git_repository_installs_and_updates() {
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());
    let ask = |body: Value| {
        http()
            .post(format!("{addr}/v1/plugins/plans"))
            .bearer_auth(key)
            .json(&body)
            .send()
    };
    let apply = |plan: &Value| {
        http()
            .post(format!(
                "{addr}/v1/plugins/plans/{}/apply",
                plan["id"].as_str().unwrap()
            ))
            .bearer_auth(key)
            .json(&json!({ "fingerprint": plan["fingerprint"] }))
            .send()
    };
    let pack = one_skill_pack("acme/launch-kit", "launch-check");
    let repo = git_repo(&pack);
    git_in(&repo, &["tag", "v1.0.0"]);
    let url = repo.to_string_lossy().to_string();

    // Never trusted: nobody checked a repository's next commit.
    let r = ask(json!({ "op": "install", "source": { "git": { "url": url } }, "trusted": true }))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // At its newest release tag.
    let r = ask(json!({ "op": "install", "source": { "git": { "url": url } } }))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plan: Value = r.json().await.unwrap();
    assert_eq!(plan["name"], "launch-kit", "{plan}");
    assert_eq!(plan["version"], "1.0.0");
    let commit = plan["source_fingerprint"].as_str().unwrap().to_string();
    assert!(commit.starts_with("git:") && commit.len() == 44, "{plan}");
    // Scanned as it is read (RFC 0056): a plain skill, nothing to read.
    assert_eq!(plan["scan"]["scanner"], "agentfellows-scan 2", "{plan}");
    assert!(plan["scan"]["files"].as_u64().unwrap() >= 1, "{plan}");
    assert_eq!(plan["scan"]["checks"], 0, "{plan}");
    let r = apply(&plan).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plugin: Value = r.json().await.unwrap();
    assert_eq!(plugin["fingerprint"], commit.as_str(), "{plugin}");
    assert_eq!(plugin["trusted"], false);
    assert_eq!(plugin["skills"], json!(["launch-check"]));
    // Installed, it is scanned again on request.
    let again: Value = http()
        .get(format!("{addr}/v1/plugins/launch-kit/scan"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(again["files"].as_u64().unwrap() >= 1, "{again}");
    assert_eq!(again["checks"], 0, "{again}");

    // Looked up again: the same commit is unchanged.
    let update = json!({ "op": "update", "name": "launch-kit" });
    let r = ask(update.clone()).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.json::<Value>().await.unwrap()["unchanged"], true);

    // Trusted at the commit installed, named in full (RFC 0055): only its
    // trust changes. A short commit, or another one, is refused.
    let full = commit.trim_start_matches("git:").to_string();
    let at = |r: &str| {
        json!({ "op": "update", "name": "launch-kit", "trusted": true,
        "source": { "git": { "url": url, "ref": r } } })
    };
    let r = ask(at(&full[..12])).await.unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let r = ask(at(&full)).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plan: Value = r.json().await.unwrap();
    assert!(
        plan["notes"].to_string().contains("only its trust changes"),
        "{plan}"
    );
    let r = apply(&plan).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    assert_eq!(r.json::<Value>().await.unwrap()["trusted"], true);
    let r = ask(at(&full)).await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["unchanged"], true);

    // A newer release tag is an update.
    let newer: Vec<(String, String)> = pack
        .iter()
        .map(|(p, t)| {
            (
                p.clone(),
                t.replace("1.0.0", "1.1.0")
                    .replace("Say it plainly.", "Say it plainly, then check it."),
            )
        })
        .collect();
    git_write(&repo, &newer, "second");
    git_in(&repo, &["tag", "v1.1.0"]);
    let r = ask(update).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plan: Value = r.json().await.unwrap();
    assert_eq!(
        (plan["from_version"].clone(), plan["version"].clone()),
        (json!("1.0.0"), json!("1.1.0")),
        "{plan}"
    );
    assert_eq!(plan["skills"][0]["change"], "changed");
    let r = apply(&plan).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let plugin: Value = r.json().await.unwrap();
    assert_eq!(plugin["version"], "1.1.0", "{plugin}");
    assert_ne!(plugin["fingerprint"], commit.as_str());
    assert_eq!(plugin["trusted"], false, "a newer commit nobody checked");
    let skill: Value = http()
        .get(format!("{addr}/v1/skills/launch-check"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(skill["version"], 2, "{skill}");
    assert_eq!(skill["source"], "plugin:launch-kit@1.1.0");

    // A branch that moves between the plan and its apply.
    let other = git_repo(&one_skill_pack("acme/notes-kit", "release-notes"));
    let source = json!({ "git": { "url": other.to_string_lossy(), "ref": "main" } });
    let plan: Value = ask(json!({ "op": "install", "source": source }))
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    git_write(
        &other,
        &[(
            "capabilities/release-notes/SKILL.md".into(),
            "---\nname: release-notes\ndescription: Notes.\n---\nLonger now.\n".into(),
        )],
        "moved",
    );
    let r = apply(&plan).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    let changed: Value = r.json().await.unwrap();
    assert_eq!(changed["error"]["code"], "changed", "{changed}");
    assert_ne!(
        changed["plan"]["source_fingerprint"],
        plan["source_fingerprint"]
    );
    let r = apply(&changed["plan"]).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    std::fs::remove_dir_all(&repo).unwrap();
    std::fs::remove_dir_all(&other).unwrap();
}

/// Skills from a repository (RFC 0054): a repository that is no pack
/// gives the skills in the folders named, or the one at its top, as a
/// plugin of its own, checked out at its default branch; a folder with no
/// SKILL.md is refused; a later commit is an update; the library lists
/// each skill with its line and its plugin, and reads a file of one.
#[tokio::test]
async fn skills_from_a_repository_install_and_are_read() {
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());
    let ask = |body: Value| {
        http()
            .post(format!("{addr}/v1/plugins/plans"))
            .bearer_auth(key)
            .json(&body)
            .send()
    };
    let apply = |plan: &Value| {
        http()
            .post(format!(
                "{addr}/v1/plugins/plans/{}/apply",
                plan["id"].as_str().unwrap()
            ))
            .bearer_auth(key)
            .json(&json!({ "fingerprint": plan["fingerprint"] }))
            .send()
    };
    let get = |path: String| http().get(format!("{addr}{path}")).bearer_auth(key).send();
    let notes =
        "---\nname: release-notes\ndescription: Writes release notes.\n---\nSay what changed.\n";
    let repo = git_repo(&[
        ("skills/release-notes/SKILL.md".into(), notes.into()),
        (
            "skills/release-notes/example.md".into(),
            "An example.\n".into(),
        ),
        ("skills/empty/README.md".into(), "Nothing here.\n".into()),
    ]);
    let url = repo.to_string_lossy().to_string();

    // A folder with no SKILL.md, and paths with no name.
    let r = ask(json!({ "op": "install", "name": "empty-kit",
        "source": { "git": { "url": url, "paths": ["skills/empty"] } } }))
    .await
    .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    let body: Value = r.json().await.unwrap();
    assert!(
        body.to_string().contains("no SKILL.md in skills/empty"),
        "{body}"
    );
    let r = ask(json!({ "op": "install",
        "source": { "git": { "url": url, "paths": ["skills/release-notes"] } } }))
    .await
    .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);

    // One skill picked from the repository.
    let source = json!({ "git": { "url": url, "paths": ["skills/release-notes"] } });
    let r = ask(json!({ "op": "install", "name": "notes-kit", "source": source }))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plan: Value = r.json().await.unwrap();
    assert_eq!(plan["skills"][0]["name"], "release-notes", "{plan}");
    assert_eq!(plan["skills"][0]["description"], "Writes release notes.");
    let commit = plan["source_fingerprint"].as_str().unwrap().to_string();
    assert!(commit.starts_with("git:") && commit.len() == 44, "{plan}");
    let r = apply(&plan).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plugin: Value = r.json().await.unwrap();
    assert_eq!(plugin["skills"], json!(["release-notes"]), "{plugin}");
    assert_eq!(plugin["trusted"], false);

    // Listed with its line and its plugin, and read file by file.
    let listed: Value = get("/v1/skills".into())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let skill = listed["skills"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "release-notes")
        .unwrap()
        .clone();
    assert_eq!(skill["description"], "Writes release notes.", "{skill}");
    assert_eq!(skill["plugin"], "notes-kit");
    let r = get("/v1/skills/release-notes/file?path=SKILL.md".into())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let file: Value = r.json().await.unwrap();
    assert_eq!(file, json!({ "path": "SKILL.md", "text": notes }));
    let r = get("/v1/skills/release-notes/file?path=example.md&version=1".into())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let r = get("/v1/skills/release-notes/file?path=missing.md".into())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);
    let r = get("/v1/skills/no-such-skill/file?path=SKILL.md".into())
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::NOT_FOUND);

    // A later commit is an update; the same commit is unchanged.
    let update = json!({ "op": "update", "name": "notes-kit" });
    let r = ask(update.clone()).await.unwrap();
    assert_eq!(r.json::<Value>().await.unwrap()["unchanged"], true);
    git_write(
        &repo,
        &[(
            "skills/release-notes/SKILL.md".into(),
            notes.replace("Say what changed.", "Say what changed, then why."),
        )],
        "second",
    );
    let r = ask(update).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plan: Value = r.json().await.unwrap();
    assert_eq!(plan["skills"][0]["change"], "changed", "{plan}");
    let r = apply(&plan).await.unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let file: Value = get("/v1/skills/release-notes/file?path=SKILL.md".into())
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        file["text"].as_str().unwrap().contains("then why"),
        "{file}"
    );

    // A skill at a repository's top takes the plugin's name.
    let top = git_repo(&[(
        "SKILL.md".into(),
        "---\nname: top-skill\ndescription: At the top.\n---\nHello.\n".into(),
    )]);
    let r = ask(json!({ "op": "install", "name": "top-skill",
        "source": { "git": { "url": top.to_string_lossy(), "paths": ["."] } } }))
    .await
    .unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let plan: Value = r.json().await.unwrap();
    assert_eq!(plan["skills"][0]["name"], "top-skill", "{plan}");
    let r = apply(&plan).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    std::fs::remove_dir_all(&repo).unwrap();
    std::fs::remove_dir_all(&top).unwrap();
}

/// A project's plugins (RFC 0053), step 5: a plugin's MCP servers are
/// never started or reached by installing it; each waits on the plugin
/// for a person, who adds it from there as any MCP server is added; a
/// removal leaves what a person added.
#[tokio::test]
async fn a_plugins_mcp_servers_wait_for_a_person() {
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let files: Vec<(&str, &str)> = vec![
        (
            "tuff-pack.toml",
            "schema = 1\nname = \"acme/desk-kit\"\nversion = \"1.0.0\"\ndescription = \"A desk.\"\n\n[build]\ntargets = [\"open-agents\"]\n\n[[capabilities]]\npath = \"capabilities/reply-well\"\n\n[[capabilities]]\npath = \"capabilities/tracker\"\n\n[[capabilities]]\npath = \"capabilities/notes\"\n",
        ),
        (
            "capabilities/reply-well/tuff.toml",
            "id = \"reply-well\"\nversion = \"1.0.0\"\ntype = \"skill\"\ndescription = \"Replying.\"\nfiles = [\"SKILL.md\"]\n",
        ),
        (
            "capabilities/reply-well/SKILL.md",
            "---\nname: reply-well\ndescription: Replying.\n---\nThank first.\n",
        ),
        (
            "capabilities/tracker/tuff.toml",
            "id = \"tracker\"\nversion = \"1.0.0\"\ntype = \"mcp-server\"\ndescription = \"The ticket system.\"\n\n[server]\ntransport = \"http\"\nurl = \"https://mcp.example.test/mcp\"\n\n[server.headers]\nAuthorization = { from_env = \"TRACKER_TOKEN\", format = \"Bearer {}\" }\n",
        ),
        (
            "capabilities/notes/tuff.toml",
            "id = \"notes\"\nversion = \"1.0.0\"\ntype = \"mcp-server\"\ndescription = \"Notes.\"\n\n[server]\ntransport = \"stdio\"\ncommand = \"npx\"\nargs = [\"-y\", \"notes-server\"]\n\n[server.env]\nNOTES_TOKEN = { from_env = \"NOTES_TOKEN\" }\n",
        ),
    ];
    let gz = tar_gz(&files);
    let archives = axum::Router::new().route(
        "/desk.tar.gz",
        axum::routing::get(move || {
            let b = gz.clone();
            async move { b }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let files_at = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, archives).await.unwrap() });
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;

    // Planned: two servers arrive, and wait.
    let source = json!({ "archive": {
        "url": format!("{files_at}/desk.tar.gz"),
        "fingerprint": fingerprint(&files, &[]),
    } });
    let (status, plan) = send(
        Method::POST,
        "/v1/plugins/plans",
        key,
        Some(json!({ "op": "install", "source": source })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{plan}");
    let mut servers: Vec<&str> = plan["mcp_servers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["name"].as_str().unwrap())
        .collect();
    servers.sort();
    assert_eq!(servers, ["notes", "tracker"], "{plan}");
    assert!(
        plan["notes"].to_string().contains("wait for a person"),
        "{plan}"
    );
    let (status, plugin) = send(
        Method::POST,
        &format!("/v1/plugins/plans/{}/apply", plan["id"].as_str().unwrap()),
        key,
        Some(json!({ "fingerprint": plan["fingerprint"] })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{plugin}");
    assert_eq!(plugin["skills"], json!(["reply-well"]));
    let server = |plugin: &Value, name: &str| -> Value {
        plugin["servers"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["name"] == name)
            .unwrap_or_else(|| panic!("no {name}: {plugin}"))
            .clone()
    };
    assert_eq!(
        server(&plugin, "tracker"),
        json!({ "name": "tracker", "transport": "http", "url": "https://mcp.example.test/mcp",
                "headers": ["Authorization"], "added": null })
    );
    assert_eq!(
        server(&plugin, "notes"),
        json!({ "name": "notes", "transport": "stdio", "command": ["npx", "-y", "notes-server"],
                "env": ["NOTES_TOKEN"], "added": null })
    );
    let (_, listed) = send(Method::GET, "/v1/mcp-servers", key, None).await;
    assert_eq!(listed["servers"], json!([]), "nothing reached: {listed}");

    // A person adds one from the plugin, as any MCP server is added.
    let from = |name: &str, server: &str, url: Option<&str>| {
        let mut body = json!({ "name": name, "title": "Tracker", "client_name": "Desk",
                               "from_plugin": { "plugin": "desk-kit", "server": server } });
        if let Some(u) = url {
            body["url"] = json!(u);
        }
        body
    };
    let (status, _) = send(
        Method::POST,
        "/v1/mcp-servers",
        key,
        Some(from("tracker", "tracker", None)),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "a person's, never a key's");
    let (status, why) = send(
        Method::POST,
        "/v1/mcp-servers",
        &session,
        Some(from(
            "tracker",
            "tracker",
            Some("https://elsewhere.test/mcp"),
        )),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    let (status, why) = send(
        Method::POST,
        "/v1/mcp-servers",
        &session,
        Some(from("notes", "notes", None)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(why.to_string().contains("/v1/mcp-programs"), "{why}");
    // Its Authorization header carries a key (RFC 0071): the person gives
    // its value as they add it.
    let (status, why) = send(
        Method::POST,
        "/v1/mcp-servers",
        &session,
        Some(from("tracker", "tracker", None)),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(why.to_string().contains("Authorization"), "{why}");
    let mut keyed = from("tracker", "tracker", None);
    keyed["headers"] = json!({ "Authorization": "Bearer tracker-key" });
    let (status, added) = send(Method::POST, "/v1/mcp-servers", &session, Some(keyed)).await;
    assert_eq!(status, StatusCode::CREATED, "{added}");
    assert_eq!(added["url"], "https://mcp.example.test/mcp", "{added}");
    assert_eq!(added["sign_in"], "header", "{added}");
    assert!(added["tools_error"].is_string(), "the server is not there");
    assert!(!added.to_string().contains("tracker-key"), "{added}");
    let (_, plugin) = send(Method::GET, "/v1/plugins/desk-kit", key, None).await;
    assert_eq!(server(&plugin, "tracker")["added"], "tracker", "{plugin}");
    let (status, _) = send(
        Method::POST,
        "/v1/mcp-servers",
        &session,
        Some(from("tracker-two", "tracker", None)),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "added once");
    let (_, listed) = send(Method::GET, "/v1/mcp-servers", key, None).await;
    assert_eq!(listed["servers"][0]["name"], "tracker", "{listed}");
    assert_eq!(listed["servers"][0]["signed_in"], true, "{listed}");

    // Removed: what the person added stays.
    let (_, plan) = send(
        Method::POST,
        "/v1/plugins/plans",
        key,
        Some(json!({ "op": "remove", "name": "desk-kit" })),
    )
    .await;
    assert!(plan["notes"].to_string().contains("stay"), "{plan}");
    let (status, _) = send(
        Method::POST,
        &format!("/v1/plugins/plans/{}/apply", plan["id"].as_str().unwrap()),
        key,
        Some(json!({ "fingerprint": plan["fingerprint"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, listed) = send(Method::GET, "/v1/mcp-servers", key, None).await;
    assert_eq!(listed["servers"][0]["name"], "tracker", "{listed}");
}

/// RFC 0053: an install asked with `take_over` takes a library skill of
/// the plugin's skill name, when its files are the plugin's exactly, in
/// place of refusing it; files that differ are refused when applying. A
/// plan says what each skill is for, as the pack does.
#[tokio::test]
async fn a_plugin_takes_over_library_skills_with_its_files() {
    let (addr, key) = start().await;
    let (addr, key) = (addr.as_str(), key.as_str());
    let skill_md = "---\nname: reply-well\ndescription: Replying to a ticket well.\n---\nThank, answer, offer.\n";
    let repo: Vec<(&str, &str)> = vec![
        ("skills/reply-well/SKILL.md", skill_md),
        ("skills/reply-well/examples/one.md", "# One\n"),
    ];
    let gz = tar_gz(&repo);
    let archives = axum::Router::new().route(
        "/repo.tar.gz",
        axum::routing::get(move || {
            let b = gz.clone();
            async move { b }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let files_at = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, archives).await.unwrap() });
    let picked = ["skills/reply-well"];
    let plan = |take_over: bool| {
        http()
            .post(format!("{addr}/v1/plugins/plans"))
            .bearer_auth(key)
            .json(&json!({
                "op": "install",
                "name": "ticket-replies",
                "take_over": take_over,
                "source": { "archive": {
                    "url": format!("{files_at}/repo.tar.gz"),
                    "fingerprint": fingerprint(&repo, &picked),
                    "paths": picked,
                    "version": "1.0.0",
                } },
            }))
            .send()
    };
    let apply = |shown: Value| {
        http()
            .post(format!(
                "{addr}/v1/plugins/plans/{}/apply",
                shown["id"].as_str().unwrap()
            ))
            .bearer_auth(key)
            .json(&json!({ "fingerprint": shown["fingerprint"] }))
            .send()
    };
    let save = |files: Value| {
        http()
            .put(format!("{addr}/v1/skills/reply-well"))
            .bearer_auth(key)
            .json(&json!({ "files": files, "source": "by-hand" }))
            .send()
    };

    // Saved by hand with one file fewer: refused without take_over, and
    // when applying with it.
    let r = save(json!([{ "path": "SKILL.md", "text": skill_md }]))
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.text().await.unwrap());
    let r = plan(false).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    let r = plan(true).await.unwrap();
    assert_eq!(r.status(), StatusCode::CREATED);
    let shown: Value = r.json().await.unwrap();
    assert_eq!(shown["take_over"], true, "{shown}");
    assert_eq!(
        shown["skills"][0]["description"], "Replying to a ticket well.",
        "{shown}"
    );
    assert_eq!(shown["skills"][0]["runs_code"], false);
    let r = apply(shown).await.unwrap();
    assert_eq!(r.status(), StatusCode::CONFLICT);
    assert!(r.text().await.unwrap().contains("files differ"));
    assert_eq!(
        http()
            .get(format!("{addr}/v1/plugins/ticket-replies"))
            .bearer_auth(key)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND
    );

    // With the plugin's files exactly: taken over, the plugin's now.
    let r = save(json!([
        { "path": "SKILL.md", "text": skill_md },
        { "path": "examples/one.md", "text": "# One\n" },
    ]))
    .await
    .unwrap();
    assert!(r.status().is_success());
    let shown: Value = plan(true).await.unwrap().json().await.unwrap();
    let r = apply(shown).await.unwrap();
    assert_eq!(
        r.status(),
        StatusCode::CREATED,
        "{}",
        r.text().await.unwrap()
    );
    let skill: Value = http()
        .get(format!("{addr}/v1/skills/reply-well"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(skill["source"], "plugin:ticket-replies@1.0.0", "{skill}");

    // take_over is for an install only.
    let r = http()
        .post(format!("{addr}/v1/plugins/plans"))
        .bearer_auth(key)
        .json(&json!({ "op": "remove", "name": "ticket-replies", "take_over": true }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
}

async fn listed_agent(addr: &str, key: &str, agent: &str) -> Value {
    http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// RFC 0041: a run starts a child, which carries its labels and whose
/// cost adds up under it; the parent's agent is woken with the child's
/// answer, even with woken work off, as the parent was asked for
/// directly; stopping a run stops every run below it, and wakes no one; a
/// child is never asked for under a run that has ended, or too deep.
/// What one run read from outside marks the runs it reaches through a child,
/// a brief or a room, and no others (RFC 0050).
#[tokio::test]
async fn outside_content_stays_marked_between_agents() {
    let fake = common::Fake::start().await;
    let (addr, key, db) = start_on_db().await;
    let agent = agent_on(&addr, &key, &fake, 50.0).await;
    let db = connect(&db).await;
    let send = |path: String, token: String, body: Value| {
        let r = http()
            .post(format!("{addr}{path}"))
            .bearer_auth(token)
            .json(&body);
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            let body: Value = r.json().await.unwrap_or(Value::Null);
            assert!(status.is_success(), "{status} {body}");
            body
        }
    };
    let ask = |body: Value| {
        let (asked, addr, key) = (send("/v1/runs".into(), key.clone(), body), &addr, &key);
        async move {
            let id = asked.await["id"].as_str().unwrap().to_string();
            wait_run(addr, key, &id, |r| r["session_id"].is_string()).await;
            id
        }
    };
    let mark = async |run: &str| {
        db.execute(
            "UPDATE agent_runtime.runs SET memory_untrusted = true WHERE id::text = $1",
            &[&run],
        )
        .await
        .unwrap();
    };
    let marked = async |run: &str| -> bool {
        db.query_one(
            "SELECT memory_untrusted FROM agent_runtime.runs WHERE id::text = $1",
            &[&run],
        )
        .await
        .unwrap()
        .get(0)
    };
    // The newest run with this label, once it has a session and is not `not`.
    let newest = async |label: &str, not: &[&str]| -> String {
        for _ in 0..600 {
            let row = db
                .query_opt(
                    "SELECT id::text FROM agent_runtime.runs
                     WHERE $1 = ANY(labels) AND session_id IS NOT NULL AND NOT (id::text = ANY($2))
                     ORDER BY created_at DESC LIMIT 1",
                    &[&label, &not],
                )
                .await
                .unwrap();
            if let Some(r) = row {
                return r.get(0);
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        panic!("no run labelled {label}");
    };

    // From a parent to its child, and from a child to the run its end wakes.
    let parent = ask(
        json!({ "agent_id": agent, "task": "linger one", "labels": ["chat:1"], "lane": "chat:1" }),
    )
    .await;
    let clean =
        ask(json!({ "agent_id": agent, "task": "linger two", "parent_run_id": parent })).await;
    assert!(
        !marked(&clean).await,
        "its parent read nothing from outside"
    );
    mark(&clean).await;
    let woken = newest("chat:1", &[&parent, &clean]).await;
    assert!(marked(&woken).await, "woken with what its child answered");
    let parent = ask(json!({ "agent_id": agent, "task": "linger three", "labels": ["chat:2"], "lane": "chat:2" })).await;
    mark(&parent).await;
    let child =
        ask(json!({ "agent_id": agent, "task": "linger four", "parent_run_id": parent })).await;
    assert!(marked(&child).await, "its parent wrote its task");

    // Between a brief's runs.
    let brief = "brief:0196f6a2-0000-7000-8000-000000000001";
    let other = "brief:0196f6a2-0000-7000-8000-000000000002";
    let first =
        ask(json!({ "agent_id": agent, "task": "Plan.", "labels": [brief], "lane": "b:1" })).await;
    assert!(!marked(&first).await);
    mark(&first).await;
    let second =
        ask(json!({ "agent_id": agent, "task": "Write.", "labels": [brief], "lane": "b:2" })).await;
    assert!(marked(&second).await, "another run of the same brief");
    let apart =
        ask(json!({ "agent_id": agent, "task": "Write.", "labels": [other], "lane": "b:3" })).await;
    assert!(!marked(&apart).await, "another brief");

    // In a room: the answer of a run that read outside content marks the
    // next run given it.
    send(
        "/v1/tools".into(),
        key.clone(),
        json!({ "name": "web.read", "kind": "webhook", "url": "http://127.0.0.1:9/", "outside": true }),
    )
    .await;
    let settings: Value = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let set = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(
            &json!({ "instructions": "Talk.", "profile_id": settings["settings"]["profile_id"],
                      "model": "qwen2.5:7b", "daily_budget_usd": 50.0, "tools": ["web.read"] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(set.status(), StatusCode::OK);
    let session = signed_in_person(&addr, &key, "Rosa").await;
    let room = send(
        "/v1/rooms".into(),
        session.clone(),
        json!({ "title": "Launch", "agents": [agent] }),
    )
    .await;
    let id = room["id"].as_str().unwrap().to_string();
    let say = |text: &'static str| {
        send(
            format!("/v1/rooms/{id}/posts"),
            session.clone(),
            json!({ "text": text }),
        )
    };
    say("Please linger over this.").await;
    let label = format!("room:{id}");
    let first = newest(&label, &[]).await;
    assert!(!marked(&first).await, "only a person spoke");
    db.execute(
        "INSERT INTO agent_runtime.tool_calls (project_id, run_id, tool, arguments, result)
         SELECT project_id, id, 'web.read', '{}', '{\"text\": \"A page.\"}'
         FROM agent_runtime.runs WHERE id::text = $1",
        &[&first],
    )
    .await
    .unwrap();
    wait_run(&addr, &key, &first, |r| r["status"] == "ended").await;
    // Its answer is said just after it ends.
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    say("And now?").await;
    let second = newest(&label, &[&first]).await;
    assert!(marked(&second).await, "given an answer drawn from outside");
}

#[tokio::test]
async fn a_run_starts_children_is_woken_by_them_and_stops_them() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let off = http()
        .put(format!("{addr}/v1/wake-settings"))
        .bearer_auth(&key)
        .json(&json!({ "on": false }))
        .send()
        .await
        .unwrap();
    assert!(off.status().is_success(), "{}", off.text().await.unwrap());
    let ask = |body: Value| {
        let r = http()
            .post(format!("{addr}/v1/runs"))
            .bearer_auth(&key)
            .json(&body)
            .send();
        async move {
            let r = r.await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap())
        }
    };
    let runs = |query: String| {
        let r = http()
            .get(format!("{addr}/v1/runs?{query}"))
            .bearer_auth(&key)
            .send();
        async move { r.await.unwrap().json::<Value>().await.unwrap()["runs"].clone() }
    };

    // A parent that is still going when its child ends; the child carries
    // its labels before its own.
    let (status, parent) = ask(json!({ "agent_id": agent, "task": "linger over the plan",
                                       "labels": ["chat:7"], "lane": "chat:7" }))
    .await;
    assert_eq!(status, StatusCode::CREATED, "{parent}");
    let parent = parent["id"].as_str().unwrap().to_string();
    wait_run(&addr, &key, &parent, |r| r["session_id"].is_string()).await;
    let (status, child) = ask(json!({ "agent_id": agent, "task": "Draft a post.",
                                      "labels": ["step:1"], "parent_run_id": parent }))
    .await;
    assert_eq!(status, StatusCode::CREATED, "{child}");
    assert_eq!(child["parent_run_id"], parent.as_str());
    assert_eq!(child["labels"], json!(["chat:7", "step:1"]));
    let child = child["id"].as_str().unwrap().to_string();
    let ended = wait_run(&addr, &key, &child, |r| r["status"] == "ended").await;
    assert_eq!(ended["outcome"], "done", "{ended}");
    let listed = runs(format!("parent_run_id={parent}")).await;
    assert_eq!(listed.as_array().unwrap().len(), 1);
    assert_eq!(listed[0]["id"], child.as_str());

    // The parent ends, its cost its own and its child's; its agent is
    // then woken on its lane with what the child answered, a run that is
    // not counted as woken work.
    let done = wait_run(&addr, &key, &parent, |r| r["status"] == "ended").await;
    assert_eq!(done["outcome"], "done", "{done}");
    assert_eq!(done["cost_usd"], common::COST);
    assert_eq!(done["tree_cost_usd"], 2.0 * common::COST);
    let mut woken = Value::Null;
    for _ in 0..600 {
        let list = runs("label=chat:7&status=ended".into()).await;
        if let Some(w) = list.as_array().unwrap().iter().find(|r| {
            r["task"]
                .as_str()
                .is_some_and(|t| t.contains("you started"))
        }) {
            woken = w.clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let task = woken["task"]
        .as_str()
        .expect("the parent's agent was woken");
    assert!(
        task.contains(&format!("The run {child} you started")),
        "{task}"
    );
    assert!(task.contains("ended: done"), "{task}");
    assert!(task.contains("Here is the draft."), "{task}");
    assert_eq!(
        woken["parent_run_id"],
        Value::Null,
        "a woken run is no child"
    );
    assert!(
        !woken["labels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l == "woken"),
        "{woken}"
    );

    // Under a parent that has ended, the work goes on (RFC 0046): the next
    // step is a child of the same parent, in its tree.
    let (status, next) =
        ask(json!({ "agent_id": agent, "task": "Draft again.", "parent_run_id": parent })).await;
    assert_eq!(status, StatusCode::CREATED, "{next}");
    assert_eq!(next["parent_run_id"], parent.as_str());
    let next = next["id"].as_str().unwrap().to_string();
    wait_run(&addr, &key, &next, |r| r["status"] == "ended").await;

    // A tree three deep; a fourth is refused.
    let (_, top) = ask(json!({ "agent_id": agent, "task": "hang on top",
                               "labels": ["chat:8"], "lane": "chat:8" }))
    .await;
    let top = top["id"].as_str().unwrap().to_string();
    wait_run(&addr, &key, &top, |r| r["session_id"].is_string()).await;
    let (_, middle) =
        ask(json!({ "agent_id": agent, "task": "hang in the middle", "parent_run_id": top })).await;
    let middle = middle["id"].as_str().unwrap().to_string();
    let (_, bottom) =
        ask(json!({ "agent_id": agent, "task": "hang at the bottom", "parent_run_id": middle }))
            .await;
    let bottom = bottom["id"].as_str().unwrap().to_string();
    let (status, deeper) =
        ask(json!({ "agent_id": agent, "task": "hang below", "parent_run_id": bottom })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{deeper}");
    assert!(
        deeper["error"]["message"]
            .as_str()
            .unwrap()
            .contains("at most 3 deep"),
        "{deeper}"
    );
    wait_run(&addr, &key, &middle, |r| r["session_id"].is_string()).await;
    wait_run(&addr, &key, &bottom, |r| r["session_id"].is_string()).await;

    // Stopping the top stops the rest, each saying why, and wakes no one.
    let stopped: Value = http()
        .post(format!("{addr}/v1/runs/{top}/stop"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(stopped["outcome"], "cancelled");
    let m = wait_run(&addr, &key, &middle, |r| r["status"] == "ended").await;
    assert_eq!(m["outcome"], "cancelled");
    assert_eq!(m["reason"], format!("its parent run {top} was stopped"));
    let b = wait_run(&addr, &key, &bottom, |r| r["status"] == "ended").await;
    assert_eq!(b["outcome"], "cancelled");
    assert_eq!(b["reason"], format!("its parent run {top} was stopped"));
    for _ in 0..250 {
        if fake.revokes() >= 3 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(fake.revokes(), 3, "every session in the tree was revoked");
    // A stopped run starts no children, even after it ended.
    let (status, refused) =
        ask(json!({ "agent_id": agent, "task": "hang again", "parent_run_id": top })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("was stopped"),
        "{refused}"
    );
    tokio::time::sleep(std::time::Duration::from_secs(6)).await;
    let after = runs("label=chat:8".into()).await;
    assert!(
        after.as_array().unwrap().iter().all(|r| !r["labels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l == "woken")),
        "a stopped tree wakes no one: {after}"
    );

    let audit: Value = http()
        .get(format!("{addr}/v1/audit?limit=200"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let asked = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["action"] == "run.requested" && e["target_id"] == child.as_str())
        .unwrap()
        .clone();
    assert_eq!(data_of(&asked)["parent_run_id"], parent.as_str());
}

/// RFC 0042: in a project with a shift hook, a child's end wakes its
/// parent's agent with a wake that prepares, so the application decides
/// the woken run under its own limits; the wake carries the task it would
/// have run and the parent's labels.
#[tokio::test]
async fn a_hooked_project_decides_the_run_a_childs_end_wakes() {
    use axum::routing::post;
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let send = |method: reqwest::Method, path: &str, body: Option<Value>| {
        let mut req = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(&key);
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req.send();
        async move { r.await.unwrap() }
    };
    send(reqwest::Method::POST, "/v1/webhook-secret", None).await;
    // The application answers one run, on what it was told, with a budget
    // of its own and the wake's labels.
    let seen = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    let kept_seen = seen.clone();
    let hook = axum::Router::new().route(
        "/shift",
        post(move |body: axum::body::Bytes| {
            let seen = kept_seen.clone();
            async move {
                let shift: Value = serde_json::from_slice(&body).unwrap();
                let wake = shift["wakes"][0].clone();
                seen.lock().unwrap().push(wake.clone());
                let task = format!("Planned. {}", wake["data"]["task"].as_str().unwrap_or(""));
                axum::Json(
                    json!({ "runs": [{ "task": task, "labels": wake["labels"], "budget_usd": 0.25,
                                             "tools": [] }] }),
                )
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook_url = format!("http://{}/shift", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, hook).await.unwrap() });
    let set = send(
        reqwest::Method::PUT,
        "/v1/shift-hook",
        Some(json!({ "url": hook_url })),
    )
    .await;
    assert_eq!(set.status(), StatusCode::OK);

    let ask = |body: Value| async {
        let r = send(reqwest::Method::POST, "/v1/runs", Some(body)).await;
        r.json::<Value>().await.unwrap()
    };
    // Still going when its child is asked for: a run that ended starts
    // no child.
    let parent = ask(json!({ "agent_id": agent, "task": "linger over the plan",
                             "labels": ["chat:7"], "lane": "chat:7" }))
    .await;
    let parent = parent["id"].as_str().unwrap().to_string();
    wait_run(&addr, &key, &parent, |r| r["session_id"].is_string()).await;
    let child =
        ask(json!({ "agent_id": agent, "task": "Draft a post.", "parent_run_id": parent })).await;
    let child = child["id"].as_str().unwrap().to_string();
    wait_run(&addr, &key, &child, |r| r["status"] == "ended").await;

    let mut woken = Value::Null;
    for _ in 0..600 {
        let list: Value = send(
            reqwest::Method::GET,
            "/v1/runs?label=chat:7&status=ended",
            None,
        )
        .await
        .json()
        .await
        .unwrap();
        if let Some(w) = list["runs"].as_array().unwrap().iter().find(|r| {
            r["task"]
                .as_str()
                .is_some_and(|t| t.contains("you started"))
        }) {
            woken = w.clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let task = woken["task"]
        .as_str()
        .expect("the parent's agent was woken");
    assert!(
        task.starts_with(&format!("Planned. The run {child} you started")),
        "{task}"
    );
    assert_eq!(woken["budget_usd"], 0.25, "{woken}");
    // Given its own tools, here none of its agent's (RFC 0047).
    assert_eq!(woken["tools"], json!([]), "{woken}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let wake = &seen[0];
    assert_eq!(wake["prepare"], true, "{wake}");
    assert_eq!(wake["key"], format!("run:{child}:ended"));
    assert_eq!(wake["data"]["child_run_id"], child.as_str());
    assert_eq!(wake["data"]["parent_run_id"], parent.as_str());
    assert_eq!(wake["labels"], json!(["chat:7"]));
}

/// RFC 0043: a run given its own tools sees and calls only those, each one
/// of its agent's; a tool or skill its agent does not have is refused.
#[tokio::test]
async fn a_run_given_its_own_tools_has_those_alone() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let post = |path: &str, body: Value| {
        let r = http()
            .post(format!("{addr}{path}"))
            .bearer_auth(&key)
            .json(&body)
            .send();
        async move {
            let r = r.await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    post("/v1/webhook-secret", json!({})).await;
    for name in ["posts.draft", "posts.publish"] {
        let (status, _) = post(
            "/v1/tools",
            json!({ "name": name, "kind": "webhook", "url": "http://127.0.0.1:9/hook",
                    "description": "A posts tool.",
                    "input_schema": { "type": "object", "additionalProperties": false } }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED);
    }
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(
            &json!({ "instructions": "Draft posts.", "profile_id": profile, "model": "qwen2.5:7b",
                        "daily_budget_usd": 5.0, "tools": ["posts.draft", "posts.publish"] }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(revised.status(), StatusCode::OK);

    // Never a tool or a skill its agent does not have.
    let (status, refused) = post(
        "/v1/runs",
        json!({ "agent_id": agent, "task": "x", "tools": ["posts.delete"] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(
        refused.to_string().contains("posts.delete is not one of"),
        "{refused}"
    );
    let (status, _) = post(
        "/v1/runs",
        json!({ "agent_id": agent, "task": "x", "skills": ["brand-voice"] }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // Fewer: the run sees and calls only the one it was given.
    let (status, run) = post(
        "/v1/runs",
        json!({ "agent_id": agent, "task": "hang around", "tools": ["posts.draft"] }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    assert_eq!(run["tools"], json!(["posts.draft"]));
    assert_eq!(run["skills"], Value::Null);
    let id = run["id"].as_str().unwrap().to_string();
    let started = wait_run(&addr, &key, &id, |r| r["session_id"].is_string()).await;
    let session = started["session_id"].as_str().unwrap();
    let manifest = fake.manifest(session);
    let service = &manifest["tools"]["services"][0];
    let (url, token) = (
        service["url"].as_str().unwrap(),
        service["token"].as_str().unwrap(),
    );
    mcp(
        url,
        token,
        session,
        "initialize",
        json!({ "protocolVersion": "2025-06-18" }),
    )
    .await;
    let (_, listed) = mcp(url, token, session, "tools/list", json!({})).await;
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["posts.draft"]);
    let (_, called) = mcp(
        url,
        token,
        session,
        "tools/call",
        json!({ "name": "posts.publish", "arguments": {} }),
    )
    .await;
    assert!(
        called.to_string().contains("posts.publish"),
        "refused: {called}"
    );
    assert_ne!(called["result"]["isError"], json!(false), "{called}");
    http()
        .post(format!("{addr}/v1/runs/{id}/stop"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
}

/// RFC 0048: a run may have its own model, served by one of the project's
/// profiles, in place of its agent's; both or neither, never beside a
/// tier, and never another project's profile.
#[tokio::test]
async fn a_run_may_have_its_own_model() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let post = |body: Value| {
        let r = http()
            .post(format!("{addr}/v1/runs"))
            .bearer_auth(&key)
            .json(&body)
            .send();
        async move {
            let r = r.await.unwrap();
            (r.status(), r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let profile = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap()["settings"]["profile_id"]
        .clone();

    let (status, run) = post(json!({ "agent_id": agent, "task": "hang around",
                                     "model": "small-model", "profile_id": profile }))
    .await;
    assert_eq!(status, StatusCode::CREATED, "{run}");
    assert_eq!(run["model"], "small-model");
    assert_eq!(run["profile_id"], profile);

    let (status, refused) = post(json!({ "agent_id": agent, "task": "x", "model": "m" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(
        refused.to_string().contains("both model and profile_id"),
        "{refused}"
    );
    let (status, refused) = post(json!({ "agent_id": agent, "task": "x", "model": "m",
                                         "profile_id": profile, "tier": 1 }))
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    let (status, refused) = post(json!({ "agent_id": agent, "task": "x", "model": "m",
                                         "profile_id": "00000000-0000-0000-0000-000000000000" }))
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert!(refused.to_string().contains("no profile"), "{refused}");
}

/// RFC 0060: the console is served at `/` and at every path outside
/// `/v1`, with its policy; `/v1` and every other method keep the API's
/// answers.
#[tokio::test]
async fn the_server_serves_the_console() {
    let (addr, _) = start().await;
    for path in [
        "/",
        "/runs",
        "/sign-in",
        "/app.js",
        "/style.css",
        "/canvases.js",
        "/questions.js",
        "/questions",
        "/canvas/canvas.js",
        "/canvas/blocks/choice.js",
    ] {
        let resp = http().get(format!("{addr}{path}")).send().await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK, "{path}");
        let policy = resp.headers()["content-security-policy"].to_str().unwrap();
        assert!(policy.contains("script-src 'self'"), "{path}: {policy}");
        assert!(policy.contains("frame-ancestors 'none'"), "{path}");
    }
    let page = http().get(format!("{addr}/")).send().await.unwrap();
    assert!(page.text().await.unwrap().contains("/app.js"));

    // A missing file, a path in /v1 and a write are the API's not found.
    for resp in [
        http()
            .get(format!("{addr}/nothing.js"))
            .send()
            .await
            .unwrap(),
        http()
            .get(format!("{addr}/v1/nothing"))
            .send()
            .await
            .unwrap(),
        http().post(format!("{addr}/runs")).send().await.unwrap(),
    ] {
        assert_eq!(resp.status(), StatusCode::NOT_FOUND);
        let body: Value = resp.json().await.unwrap();
        assert_eq!(body["error"]["code"], "not_found");
    }
}

/// RFC 0060: a person signs in with no name given. A new passkey is asked
/// to be one the browser can find by itself; the sign-in names no passkey,
/// and the passkey's user handle says whose it is. One without a user
/// handle, or another person's, is refused.
#[tokio::test]
async fn a_person_signs_in_with_a_passkey_the_browser_finds() {
    use base64::Engine;
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let (addr, key) = start().await;
    let mut device = WebauthnAuthenticator::new(SoftPasskey::new(true));

    // Registering: the options ask for a passkey the browser can find.
    let invited: Value = http()
        .post(format!("{addr}/v1/people"))
        .bearer_auth(&key)
        .json(&json!({ "name": "Ada" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let person = invited["person"]["id"].as_str().unwrap().to_string();
    let started: Value = http()
        .post(format!("{addr}/v1/passkeys/register/start"))
        .json(&json!({ "invite": invited["invite"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let selection = &started["options"]["publicKey"]["authenticatorSelection"];
    assert_eq!(selection["residentKey"], "preferred", "{selection}");
    // The test's passkey cannot be found by itself, as a security key may
    // not: asked for one as preferred, not required, it is still made.
    let options = serde_json::from_value(started["options"].clone()).unwrap();
    let credential = device
        .do_registration(url::Url::parse(ORIGIN).unwrap(), options)
        .unwrap();
    let credential_id = serde_json::to_value(&credential).unwrap()["rawId"].clone();
    let registered = http()
        .post(format!("{addr}/v1/passkeys/register/finish"))
        .json(&json!({ "ceremony": started["ceremony"], "credential": credential }))
        .send()
        .await
        .unwrap();
    assert_eq!(registered.status(), StatusCode::CREATED);

    // Signing in with the person's id as the passkey's user handle, as a
    // passkey the browser found answers.
    let handle = |id: &str| {
        let uuid = webauthn_rs::prelude::Uuid::parse_str(id).unwrap();
        base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(uuid.as_bytes())
    };
    let signed_in = discover(&addr, &credential_id, &mut device, Some(handle(&person))).await;
    assert_eq!(signed_in.status(), StatusCode::OK);
    let signed_in: Value = signed_in.json().await.unwrap();
    assert_eq!(signed_in["person"]["id"], person.as_str());
    let session = signed_in["session"].as_str().unwrap();
    let project = http()
        .get(format!("{addr}/v1/project"))
        .bearer_auth(session)
        .send()
        .await
        .unwrap();
    assert_eq!(project.status(), StatusCode::OK);

    let no_handle = discover(&addr, &credential_id, &mut device, None).await;
    assert_eq!(no_handle.status(), StatusCode::BAD_REQUEST);
    let nobody = discover(
        &addr,
        &credential_id,
        &mut device,
        Some(handle("00000000-0000-4000-8000-000000000000")),
    )
    .await;
    assert_eq!(nobody.status(), StatusCode::BAD_REQUEST);
}

/// A sign-in with no person named, answered by the passkey on `device`
/// with `handle` as its user handle.
async fn discover(
    addr: &str,
    credential_id: &Value,
    device: &mut webauthn_authenticator_rs::WebauthnAuthenticator<
        webauthn_authenticator_rs::softpasskey::SoftPasskey,
    >,
    handle: Option<String>,
) -> reqwest::Response {
    let started: Value = http()
        .post(format!("{addr}/v1/passkeys/sign-in/start"))
        .json(&json!({}))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut options = started["options"].clone();
    let named = &options["publicKey"]["allowCredentials"];
    assert!(
        named.is_null() || named.as_array().unwrap().is_empty(),
        "{options}"
    );
    // A browser looks the passkey up by itself; the test's passkey is
    // told which one.
    options["publicKey"]["allowCredentials"] =
        json!([{ "type": "public-key", "id": credential_id }]);
    let options = serde_json::from_value(options).unwrap();
    let assertion = device
        .do_authentication(url::Url::parse(ORIGIN).unwrap(), options)
        .unwrap();
    let mut assertion = serde_json::to_value(&assertion).unwrap();
    assertion["response"]["userHandle"] = json!(handle);
    http()
        .post(format!("{addr}/v1/passkeys/sign-in/finish"))
        .json(&json!({ "ceremony": started["ceremony"], "credential": assertion }))
        .send()
        .await
        .unwrap()
}

/// RFC 0065: a server still given `FELLA_AGENT_PLACES` refuses to start,
/// and names the setting's new name.
#[test]
fn the_server_refuses_the_old_agent_places_setting() {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fella-server"))
        .arg("serve")
        .env("FELLA_AGENT_PLACES", "2")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{said}");
    assert!(said.contains("FELLA_AGENT_MAX_RUNS"), "{said}");
}

/// RFC 0060: `fella-server invite NAME` invites a person by whoever runs
/// the server, and prints the link that joins them.
#[tokio::test]
async fn the_server_invites_the_first_person() {
    let (addr, _, url) = start_on_db().await;
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_fella-server"))
        .args(["invite", "Grace"])
        .env("FELLA_DATABASE_URL", &url)
        .env("FELLA_ORIGIN", "https://agents.example.com")
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("Grace is invited"), "{text}");
    let link = text
        .lines()
        .find(|l| l.starts_with("https://agents.example.com/join#"))
        .unwrap_or_else(|| panic!("no link: {text}"));
    let invite = link.split('#').nth(1).unwrap();
    let started = http()
        .post(format!("{addr}/v1/passkeys/register/start"))
        .json(&json!({ "invite": invite }))
        .send()
        .await
        .unwrap();
    assert_eq!(started.status(), StatusCode::OK);
}

/// RFC 0060, section 6: the project's totals by day and agent, from the
/// ledger, the runs and the proposals, over the days asked for.
#[tokio::test]
async fn insights_add_up_spend_runs_and_decisions_by_day() {
    use chrono::{Duration, SecondsFormat, Utc};
    let (addr, key, url) = start_on_db().await;
    let agent = |name: &'static str| {
        let (addr, key) = (addr.clone(), key.clone());
        async move {
            let made: Value = http()
                .post(format!("{addr}/v1/members"))
                .bearer_auth(&key)
                .json(&json!({ "kind": "agent", "name": name }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            made["id"].as_str().unwrap().to_string()
        }
    };
    let (ada, bo) = (agent("Ada").await, agent("Bo").await);

    // Today's runs start at midnight (UTC) at the earliest and last up to
    // five minutes; a run may not end in the future, so just after
    // midnight the test waits until they can have ended.
    let midnight = Utc::now()
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .unwrap()
        .and_utc();
    let ready = midnight + Duration::minutes(6);
    if let Ok(wait) = (ready - Utc::now()).to_std() {
        tokio::time::sleep(wait).await;
    }
    let now = Utc::now();
    let at = |t: chrono::DateTime<Utc>| t.to_rfc3339_opts(SecondsFormat::Secs, true);
    let day = |t: chrono::DateTime<Utc>| t.format("%Y-%m-%d").to_string();
    // A run imported as it happened: asked for at `asked`, taking
    // `seconds`, costing `usd`.
    let import = |id: &str, agent: &str, outcome: &str, asked, seconds: i64, usd: f64| {
        let asked: chrono::DateTime<Utc> = asked;
        let ended = asked + Duration::seconds(seconds);
        http()
            .post(format!("{addr}/v1/imports/runs"))
            .bearer_auth(&key)
            .json(&json!({
                "id": id, "agent_id": agent, "task": "Read the week's papers",
                "outcome": outcome, "answer": "",
                "created_by": { "kind": "human", "id": "owner" },
                "created_at": at(asked), "started_at": at(asked), "ended_at": at(ended),
                "session_id": format!("s-{id}"),
                "ledger": [{ "seq": 1, "model": "deepseek-chat", "input_tokens": 10,
                             "output_tokens": 10, "cost_usd": usd, "occurred_at": at(ended) }]
            }))
            .send()
    };
    let yesterday = now - Duration::days(1);
    // Half an hour ago, or midnight (UTC) if that was nearer: within half an
    // hour of midnight, half an hour ago is yesterday.
    let today = (now - Duration::minutes(30)).max(midnight);
    let r1 = "0196f6a2-0000-7000-8000-0000000000c1";
    for (id, who, outcome, when, seconds, usd) in [
        (r1, &ada, "done", yesterday, 60, 0.5),
        (
            "0196f6a2-0000-7000-8000-0000000000c2",
            &ada,
            "failed",
            today,
            120,
            0.25,
        ),
        (
            "0196f6a2-0000-7000-8000-0000000000c3",
            &bo,
            "done",
            today,
            300,
            1.0,
        ),
        // Older than the days asked for: left out.
        (
            "0196f6a2-0000-7000-8000-0000000000c4",
            &bo,
            "done",
            now - Duration::days(20),
            30,
            9.0,
        ),
    ] {
        assert_eq!(
            import(id, who, outcome, when, seconds, usd)
                .await
                .unwrap()
                .status(),
            StatusCode::CREATED
        );
    }

    // Decisions: one approved after two hours, one declined after a
    // minute, one declined after thirty hours, and one still waiting,
    // which is not a decision.
    let db = connect(&url).await;
    for (status, waited, decided) in [
        ("approved", 7200, Some(now - Duration::minutes(5))),
        ("declined", 60, Some(now - Duration::minutes(4))),
        ("declined", 30 * 3600, Some(now - Duration::minutes(3))),
        ("pending", 0, None),
    ] {
        let decided: Option<chrono::DateTime<Utc>> = decided;
        let created = decided.unwrap_or(now) - Duration::seconds(waited);
        db.execute(
            "INSERT INTO agent_runtime.proposals (project_id, run_id, member_id, tool, arguments,
                 untrusted, status, expires_at, created_at, decided_at, proposed_by_kind, proposed_by_id)
             SELECT project_id, id, member_id, 'web.post', '{}', false, $2, now() + interval '1 day',
                    $3, $4, 'agent', member_id::text
             FROM agent_runtime.runs WHERE id = $1::text::uuid",
            &[&r1, &status, &created, &decided],
        )
        .await
        .unwrap();
    }

    // Tool calls (RFC 0061, section 10): a connector's tool that ran three
    // times and failed once, and was refused once by its connection's
    // limits, which is not a call that ran; and a webhook tool that failed.
    db.execute(
        "INSERT INTO agent_runtime.tools (project_id, name, kind)
         SELECT project_id, 'web.search', 'connector' FROM agent_runtime.runs WHERE id = $1::text::uuid",
        &[&r1],
    )
    .await
    .unwrap();
    for (tool, result, refused_by) in [
        ("web.search", Some(json!({ "results": [] })), None),
        ("web.search", Some(json!({ "results": [] })), None),
        ("web.search", None, None),
        ("web.search", None, Some("connector-limits")),
        ("posts.draft", None, None),
        ("posts.draft", None, Some("max-drafts")),
        ("posts.draft", None, Some("max-drafts")),
        ("posts.publish", None, Some("no-send-after-outside")),
    ] {
        let refused_by: Option<&str> = refused_by;
        db.execute(
            "INSERT INTO agent_runtime.tool_calls (project_id, run_id, tool, arguments, result, refused_by, created_at)
             SELECT project_id, id, $2, '{}', $3, $4, now() - interval '10 minutes'
             FROM agent_runtime.runs WHERE id = $1::text::uuid",
            &[&r1, &tool, &result, &refused_by],
        )
        .await
        .unwrap();
    }

    let read = |days: &str| {
        http()
            .get(format!("{addr}/v1/insights{days}"))
            .bearer_auth(&key)
            .send()
    };
    let got: Value = read("?days=7").await.unwrap().json().await.unwrap();
    assert_eq!(got["days"], 7);
    assert_eq!(got["to"], day(now));
    assert_eq!(got["from"], day(now - Duration::days(6)));

    let spend = |who: &str, when| {
        got["spend"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|s| s["agent_id"] == who && s["day"] == day(when))
            .map(|s| s["usd"].as_f64().unwrap())
            .sum::<f64>()
    };
    assert!(
        (spend(&ada, yesterday + Duration::seconds(60)) - 0.5).abs() < 1e-9,
        "{got}"
    );
    assert!(
        (spend(&bo, today + Duration::seconds(300)) - 1.0).abs() < 1e-9,
        "{got}"
    );
    let total: f64 = got["spend"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["usd"].as_f64().unwrap())
        .sum();
    assert!(
        (total - 1.75).abs() < 1e-9,
        "the old run is left out: {got}"
    );

    let runs: Vec<(String, String, i64)> = got["runs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            (
                r["agent_id"].as_str().unwrap().to_string(),
                r["outcome"].as_str().unwrap().to_string(),
                r["count"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(runs.len(), 3, "{got}");
    assert!(runs.contains(&(ada.clone(), "failed".into(), 1)), "{got}");

    let times = got["run_times"].as_array().unwrap();
    let ada_times = times
        .iter()
        .find(|t| t["agent_id"] == ada.as_str())
        .unwrap();
    assert_eq!(ada_times["runs"], 2);
    assert_eq!(
        ada_times["median_seconds"], 90.0,
        "the mean of the middle two"
    );

    let decisions = got["decisions"].as_array().unwrap();
    assert_eq!(decisions.len(), 2, "pending is not a decision: {got}");
    let approved = decisions
        .iter()
        .find(|d| d["status"] == "approved")
        .unwrap();
    assert_eq!(approved["count"], 1);
    assert_eq!(approved["waited_over_an_hour"], 1);
    assert_eq!(approved["median_wait_seconds"], 7200.0);
    assert_eq!(approved["waited_over_a_day"], 0);
    let declined = decisions
        .iter()
        .find(|d| d["status"] == "declined")
        .unwrap();
    assert_eq!(
        (&declined["count"], &declined["waited_over_a_day"]),
        (&json!(2), &json!(1)),
        "{got}"
    );

    let calls: Vec<(String, String, i64, i64)> = got["tool_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                c["tool"].as_str().unwrap().to_string(),
                c["connection"].as_str().unwrap().to_string(),
                c["calls"].as_i64().unwrap(),
                c["failed"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        calls,
        [
            ("posts.draft".into(), String::new(), 1, 1),
            ("web.search".into(), "web".into(), 3, 1),
        ],
        "the refused calls did not run: {got}"
    );
    let refused: Vec<(String, String, String, String, i64)> = got["refused_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let s = |k: &str| c[k].as_str().unwrap().to_string();
            (
                s("tool"),
                s("connection"),
                s("reason"),
                s("rule"),
                c["count"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        refused,
        [
            (
                "posts.draft".into(),
                String::new(),
                "guardrail".into(),
                "max-drafts".into(),
                2
            ),
            (
                "posts.publish".into(),
                String::new(),
                "outside_content".into(),
                String::new(),
                1
            ),
            (
                "web.search".into(),
                "web".into(),
                "connection_limits".into(),
                String::new(),
                1
            ),
        ],
        "{got}"
    );

    let month: Value = read("").await.unwrap().json().await.unwrap();
    assert_eq!(month["days"], 30, "30 days unless asked");
    assert_eq!(
        month["spend"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["usd"].as_f64().unwrap())
            .sum::<f64>(),
        10.75
    );
    for wrong in ["?days=0", "?days=91"] {
        assert_eq!(read(wrong).await.unwrap().status(), StatusCode::BAD_REQUEST);
    }
}

/// RFC 0062, step 2: a profile with two sandbox hosts places each run on
/// the one with fewer runs going, keeps it there, gives a host that stops
/// answering no new runs, and ends its runs `lost` once it has been silent.
#[tokio::test]
async fn runs_go_to_a_profiles_hosts_and_a_silent_hosts_runs_are_lost() {
    let (a, b) = (common::Fake::start().await, common::Fake::start().await);
    let (addr, key) = start().await;
    let send = |method: reqwest::Method, path: String, body: Option<Value>| {
        let mut req = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(&key);
        if let Some(b) = body {
            req = req.json(&b);
        }
        async move {
            let r = req.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let (status, profile) = send(
        reqwest::Method::POST,
        "/v1/profiles".into(),
        Some(
            json!({ "name": "Hosts", "kind": "compatible", "service_url": "http://ignored:1",
                     "hosts": [a.url, b.url, a.url], "key_env": "AW_FAKE_KEY" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{profile}");
    // The hosts, each once; the first is the service.
    assert_eq!(profile["hosts"], json!([a.url, b.url]), "{profile}");
    assert_eq!(profile["service_url"], json!(a.url));
    let (_, agent) = send(
        reqwest::Method::POST,
        "/v1/members".into(),
        Some(json!({ "kind": "agent", "name": "Ada" })),
    )
    .await;
    let agent = agent["id"].as_str().unwrap().to_string();
    let (status, _) = send(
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
        let (status, run) = send(
            reqwest::Method::POST,
            "/v1/runs".into(),
            Some(json!({ "agent_id": agent, "task": "Read the papers and hang on." })),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{run}");
        run["id"].as_str().unwrap().to_string()
    };
    // Waits until the run is as `done` says.
    let wait = |id: String, done: fn(&Value) -> bool| async move {
        for _ in 0..1000 {
            let (_, run) = send(reqwest::Method::GET, format!("/v1/runs/{id}"), None).await;
            if done(&run) {
                return run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("never as wanted: {id}");
    };
    let started = |r: &Value| r["session_id"].is_string();

    // A change that names only the service keeps the other host.
    let (status, changed) = send(
        reqwest::Method::PUT,
        format!("/v1/profiles/{}", profile["id"].as_str().unwrap()),
        Some(json!({ "name": "Hosts", "kind": "compatible", "service_url": a.url, "key_env": "AW_FAKE_KEY" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{changed}");
    assert_eq!(changed["hosts"], json!([a.url, b.url]), "{changed}");

    // Two runs: one on each host.
    let first = wait(ask().await, started).await;
    let second = wait(ask().await, started).await;
    let on: std::collections::HashSet<&str> = [&first, &second]
        .iter()
        .map(|r| r["host"].as_str().unwrap())
        .collect();
    assert_eq!(on.len(), 2, "one on each host: {first} {second}");
    assert_eq!((a.created(), b.created()), (1, 1));

    // Both answer: two parts, each with its run.
    let (_, parts) = send(reqwest::Method::GET, "/v1/health/parts".into(), None).await;
    let host_part = |parts: &Value, url: &str| {
        parts["parts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == format!("sandbox host {url}"))
            .cloned()
            .unwrap_or_else(|| panic!("no part for {url}: {parts}"))
    };
    let a_part = host_part(&parts, &a.url);
    assert!(
        a_part["detail"].as_str().unwrap().ends_with("1 run going"),
        "{a_part}"
    );

    // The first host goes away: the worker hears nothing from it.
    a.stop();
    let on_a = if first["host"] == json!(a.url) {
        &first
    } else {
        &second
    };
    for _ in 0..500 {
        let (_, parts) = send(reqwest::Method::GET, "/v1/health/parts".into(), None).await;
        if host_part(&parts, &a.url)["status"] == "down" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let (_, parts) = send(reqwest::Method::GET, "/v1/health/parts".into(), None).await;
    assert_eq!(host_part(&parts, &a.url)["status"], "down", "{parts}");

    // A new run goes to the host that answers, though it has more going.
    let third = wait(ask().await, started).await;
    assert_eq!(third["host"], json!(b.url), "{third}");
    assert_eq!(b.created(), 2);

    // The silent host's run ends lost, with why.
    let lost = wait(on_a["id"].as_str().unwrap().to_string(), |r| {
        r["status"] == "ended"
    })
    .await;
    assert_eq!(lost["outcome"], "interrupted", "{lost}");
    assert!(lost["reason"].as_str().unwrap().contains(&a.url), "{lost}");
    // The other host's runs go on.
    let (_, other) = send(
        reqwest::Method::GET,
        format!("/v1/runs/{}", third["id"].as_str().unwrap()),
        None,
    )
    .await;
    assert_eq!(other["status"], "running", "{other}");
}

/// RFC 0067: a run hands a piece of its task to a subagent through the MCP
/// door and gets its answer in the call; the subagent is a child run of
/// the same agent, marked as one, and its end wakes no one. A subagent is
/// refused a tool its parent does not have, and a run of an agent whose
/// subagents are off is not given the tool.
#[tokio::test]
async fn a_run_gets_its_subagents_answer_in_the_call() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let parent = ask_run(&addr, &key, &agent, "hang on the plan").await;
    let running = wait_run(&addr, &key, &parent, |r| r["session_id"].is_string()).await;
    let session = running["session_id"].as_str().unwrap().to_string();
    let service = fake.manifest(&session)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );

    let (_, listed) = mcp(&url, &token, &session, "tools/list", json!({})).await;
    assert!(
        listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "subagent_run"),
        "{listed}"
    );

    let call = |args: Value| {
        let (url, token, session) = (url.clone(), token.clone(), session.clone());
        async move {
            let params = json!({ "name": "subagent_run", "arguments": args });
            mcp(&url, &token, &session, "tools/call", params).await.1["result"].clone()
        }
    };
    let result = call(json!({ "task": "Find three sources.\nSay exactly: Three sources." })).await;
    assert_ne!(result["isError"], true, "{result}");
    let out: Value = serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(out["outcome"], "done", "{out}");
    assert_eq!(out["answer"], "Three sources.", "{out}");
    let child = out["run_id"].as_str().unwrap().to_string();

    let child_run = wait_run(&addr, &key, &child, |r| r["status"] == "ended").await;
    assert_eq!(child_run["parent_run_id"], parent.as_str());
    assert_eq!(child_run["subagent"], true);
    assert_eq!(child_run["agent_id"], agent.as_str());

    // A tool the parent does not have is refused, and nothing is asked for.
    let refused = call(json!({ "task": "Post it.", "tools": ["web.post"] })).await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("may not give the tool web.post"),
        "{refused}"
    );
    let children: Value = http()
        .get(format!("{addr}/v1/runs?parent_run_id={parent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(children["runs"].as_array().unwrap().len(), 1, "{children}");

    // Its answer was given in the call: the parent's agent is not woken.
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let all: Value = http()
        .get(format!("{addr}/v1/runs?agent_id={agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(
        !all["runs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["task"].as_str().unwrap_or("").contains("you started")),
        "{all}"
    );

    // An agent whose subagents are off is not given the tool.
    let settings: Value = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut settings = settings["settings"].clone();
    settings["subagents"] = json!("off");
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(&settings)
        .send()
        .await
        .unwrap();
    assert_eq!(
        revised.status(),
        StatusCode::OK,
        "{}",
        revised.text().await.unwrap()
    );
    let other = ask_run(&addr, &key, &agent, "hang on the other plan").await;
    let running = wait_run(&addr, &key, &other, |r| r["session_id"].is_string()).await;
    let session = running["session_id"].as_str().unwrap().to_string();
    let services = fake.manifest(&session)["tools"]["services"].clone();
    if let Some(service) = services.get(0) {
        let (url, token) = (
            service["url"].as_str().unwrap(),
            service["token"].as_str().unwrap(),
        );
        let (_, listed) = mcp(url, token, &session, "tools/list", json!({})).await;
        assert!(
            !listed["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "subagent_run"),
            "{listed}"
        );
    }
}

/// RFC 0067 section 4: a subagent takes a place under its agent's limit
/// like any run. With the agent held to one run at once, the parent holds
/// that place, so the call answers at once that the child waits, a
/// second call is past `max_subagents`, and when the parent ends the
/// child runs and its answer wakes the parent's agent.
#[tokio::test]
async fn a_subagent_held_back_by_a_full_limit_answers_by_a_wake() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let off = http()
        .put(format!("{addr}/v1/wake-settings"))
        .bearer_auth(&key)
        .json(&json!({ "on": false }))
        .send()
        .await
        .unwrap();
    assert!(off.status().is_success());
    let settings: Value = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut settings = settings["settings"].clone();
    settings["max_subagents"] = json!(1);
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(&settings)
        .send()
        .await
        .unwrap();
    assert_eq!(
        revised.status(),
        StatusCode::OK,
        "{}",
        revised.text().await.unwrap()
    );
    let set = http()
        .put(format!("{addr}/v1/limits/agent:{agent}"))
        .bearer_auth(&key)
        .json(&json!({ "max_concurrent": 1 }))
        .send()
        .await
        .unwrap();
    assert_eq!(
        set.status(),
        StatusCode::OK,
        "{}",
        set.text().await.unwrap()
    );

    let parent = ask_run(&addr, &key, &agent, "linger over the plan").await;
    let running = wait_run(&addr, &key, &parent, |r| r["session_id"].is_string()).await;
    let session = running["session_id"].as_str().unwrap().to_string();
    let service = fake.manifest(&session)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    let call = |task: &str| {
        let (url, token, session) = (url.clone(), token.clone(), session.clone());
        let params = json!({ "name": "subagent_run", "arguments": { "task": task } });
        async move { mcp(&url, &token, &session, "tools/call", params).await.1["result"].clone() }
    };

    let started = std::time::Instant::now();
    let result = call("Say exactly: Later.").await;
    assert!(
        started.elapsed() < std::time::Duration::from_secs(30),
        "it did not wait the whole wait"
    );
    assert_ne!(result["isError"], true, "{result}");
    let text = result["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("{result}"));
    let out: Value = serde_json::from_str(text).unwrap();
    assert_eq!(out["status"], "queued", "{out}");
    assert!(
        out["waiting_for"].as_str().unwrap().contains("agent:"),
        "{out}"
    );
    let child = out["run_id"].as_str().unwrap().to_string();

    let second = call("Say exactly: Too many.").await;
    assert_eq!(second["isError"], true, "{second}");
    assert!(
        second["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("1 subagents going"),
        "{second}"
    );

    // The parent ends, the child takes its place, and its answer wakes the
    // parent's agent.
    let mut ended = Value::Null;
    for _ in 0..600 {
        ended = http()
            .get(format!("{addr}/v1/runs/{child}"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if ended["status"] == "ended" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert_eq!(ended["outcome"], "done", "{ended}");
    let mut woken = Value::Null;
    for _ in 0..600 {
        let list: Value = http()
            .get(format!("{addr}/v1/runs?agent_id={agent}"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        if let Some(w) = list["runs"].as_array().unwrap().iter().find(|r| {
            r["task"]
                .as_str()
                .is_some_and(|t| t.contains(&format!("The run {child} you started")))
        }) {
            woken = w.clone();
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let task = woken["task"]
        .as_str()
        .expect("the parent's agent was woken");
    assert!(task.contains("Later."), "{task}");
}

/// RFC 0068: an agent hands a piece to a helper, another agent of the
/// project named in its settings. The helper's run has the helper's own
/// tools, a sending tool the parent lacks among them; its answer comes in
/// the call; and when the parent read outside content, the helper's send
/// waits for a person. Settings that name a helper wrongly are refused.
#[tokio::test]
async fn an_agent_hands_a_piece_to_a_helper() {
    let fake = common::Fake::start().await;
    let (addr, key, _db) = start_on_db().await;
    let parent_agent = agent_on(&addr, &key, &fake, 5.0).await;
    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, done) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    for tool in [
        json!({ "name": "web.read", "kind": "webhook", "url": app, "outside": true }),
        json!({ "name": "posts.send", "kind": "webhook", "url": app, "sends": true }),
    ] {
        let added = http()
            .post(format!("{addr}/v1/tools"))
            .bearer_auth(&key)
            .json(&tool)
            .send()
            .await
            .unwrap();
        assert_eq!(added.status(), StatusCode::CREATED);
    }
    let parent_now: Value = http()
        .get(format!("{addr}/v1/agents/{parent_agent}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let profile = parent_now["settings"]["profile_id"].clone();
    let group = parent_now["member"]["group_id"].clone();
    let put = |id: String, settings: Value| {
        let (addr, key) = (addr.clone(), key.clone());
        async move {
            let answer = http()
                .put(format!("{addr}/v1/agents/{id}/settings"))
                .bearer_auth(&key)
                .json(&settings)
                .send()
                .await
                .unwrap();
            (answer.status(), answer.text().await.unwrap())
        }
    };

    // The helper: it alone may send.
    let helper: Value = http()
        .post(format!("{addr}/v1/members"))
        .bearer_auth(&key)
        .json(&json!({ "kind": "agent", "name": "Sender", "group_id": group }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let helper = helper["id"].as_str().unwrap().to_string();
    let helper_settings = |about: Option<&str>| {
        let mut s = json!({ "instructions": "Send posts.", "profile_id": profile, "model": "qwen2.5:7b",
                            "daily_budget_usd": 5.0, "tools": ["posts.send"] });
        if let Some(a) = about {
            s["about"] = json!(a);
        }
        s
    };
    let (status, _) = put(helper.clone(), helper_settings(None)).await;
    assert_eq!(status, StatusCode::OK);
    let parent_settings = |helpers: Value, subagents: &str| {
        json!({ "instructions": "Read, then hand on.", "profile_id": profile, "model": "qwen2.5:7b",
                "daily_budget_usd": 5.0, "tools": ["web.read"], "subagents": subagents,
                "helpers": helpers })
    };

    // Refused: a helper with no about line, the agent itself, and helpers
    // without the server's subagents.
    let (status, why) = put(
        parent_agent.clone(),
        parent_settings(json!([helper]), "server"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    assert!(why.contains("Sender has no about line"), "{why}");
    let (status, _) = put(helper.clone(), helper_settings(Some("Sends posts."))).await;
    assert_eq!(status, StatusCode::OK);
    let (status, why) = put(
        parent_agent.clone(),
        parent_settings(json!([parent_agent]), "server"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    assert!(why.contains("not its own helper"), "{why}");
    let (status, why) = put(
        parent_agent.clone(),
        parent_settings(json!([helper]), "off"),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    assert!(why.contains("helpers need subagents: server"), "{why}");
    let (status, why) = put(
        parent_agent.clone(),
        parent_settings(json!([helper]), "server"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");

    // A run of the parent, and its MCP door.
    let start = |task: &'static str| {
        let (addr, key, agent) = (addr.clone(), key.clone(), parent_agent.clone());
        let fake = &fake;
        async move {
            let run = ask_run(&addr, &key, &agent, task).await;
            let started = wait_run(&addr, &key, &run, |r| r["session_id"].is_string()).await;
            let session = started["session_id"].as_str().unwrap().to_string();
            let service = fake.manifest(&session)["tools"]["services"][0].clone();
            (
                run,
                service["url"].as_str().unwrap().to_string(),
                service["token"].as_str().unwrap().to_string(),
                session,
            )
        }
    };
    let (parent, url, token, session) = start("hang on the plan").await;

    // The tool names the helper with its line.
    let (_, listed) = mcp(&url, &token, &session, "tools/list", json!({})).await;
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "subagent_run")
        .unwrap()
        .clone();
    assert!(
        tool["description"]
            .as_str()
            .unwrap()
            .contains("- Sender: Sends posts."),
        "{tool}"
    );
    assert_eq!(
        tool["inputSchema"]["properties"]["agent"]["enum"],
        json!(["Sender"])
    );

    let call = |url: String, token: String, session: String, args: Value| async move {
        let params = json!({ "name": "subagent_run", "arguments": args });
        mcp(&url, &token, &session, "tools/call", params).await.1["result"].clone()
    };
    let out = |result: &Value| -> Value {
        serde_json::from_str(result["content"][0]["text"].as_str().unwrap()).unwrap()
    };

    // Its answer comes in the call; the run is the helper's.
    let result = call(
        url.clone(),
        token.clone(),
        session.clone(),
        json!({ "agent": "Sender", "task": "Say exactly: Ready to send." }),
    )
    .await;
    assert_ne!(result["isError"], true, "{result}");
    let answered = out(&result);
    assert_eq!(answered["answer"], "Ready to send.", "{answered}");
    let child = wait_run(&addr, &key, answered["run_id"].as_str().unwrap(), |r| {
        r["status"] == "ended"
    })
    .await;
    assert_eq!(child["agent_id"], helper.as_str());
    assert_eq!(child["parent_run_id"], parent.as_str());
    assert_eq!(child["subagent"], true);

    // Refused: an agent that is not a helper, and a tool the helper lacks.
    let refused = call(
        url.clone(),
        token.clone(),
        session.clone(),
        json!({ "agent": "Nobody", "task": "Do it." }),
    )
    .await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Nobody is not one of this agent's helpers: Sender"),
        "{refused}"
    );
    let refused = call(
        url.clone(),
        token.clone(),
        session.clone(),
        json!({ "agent": "Sender", "task": "Read it.", "tools": ["web.read"] }),
    )
    .await;
    assert!(
        refused["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Sender does not have the tool web.read"),
        "{refused}"
    );

    // A helper's run, held while the test calls its tools: `then` makes
    // its call of `posts.send` and gives back what came of it.
    let through_helper = |url: String, token: String, session: String, parent: String| {
        let (addr, key) = (addr.clone(), key.clone());
        let fake = &fake;
        async move {
            let held = tokio::spawn(call(
                url,
                token,
                session,
                json!({ "agent": "Sender", "task": "hang on, then send" }),
            ));
            let children = loop {
                let listed: Value = http()
                    .get(format!("{addr}/v1/runs?parent_run_id={parent}"))
                    .bearer_auth(&key)
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                let going: Vec<Value> = listed["runs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|r| r["status"] != "ended")
                    .cloned()
                    .collect();
                if !going.is_empty() {
                    break going;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            };
            let id = children[0]["id"].as_str().unwrap().to_string();
            let running = wait_run(&addr, &key, &id, |r| r["session_id"].is_string()).await;
            let session = running["session_id"].as_str().unwrap().to_string();
            let service = fake.manifest(&session)["tools"]["services"][0].clone();
            let (_, sent) = mcp(
                service["url"].as_str().unwrap(),
                service["token"].as_str().unwrap(),
                &session,
                "tools/call",
                json!({ "name": "posts.send", "arguments": { "text": "Launch day" } }),
            )
            .await;
            http()
                .post(format!("{addr}/v1/runs/{id}/stop"))
                .bearer_auth(&key)
                .send()
                .await
                .unwrap();
            held.await.unwrap();
            sent["result"].clone()
        }
    };

    // The helper sends with a tool its parent does not have.
    let before = done.load(Ordering::Relaxed);
    let sent = through_helper(url.clone(), token.clone(), session.clone(), parent.clone()).await;
    assert_ne!(sent["isError"], true, "{sent}");
    assert_eq!(done.load(Ordering::Relaxed), before + 1);

    // A parent that read outside content: its helper sends nothing.
    let (tainted, url, token, session) = start("hang around, reading").await;
    let (_, read) = mcp(
        &url,
        &token,
        &session,
        "tools/call",
        json!({ "name": "web.read", "arguments": { "text": "a page" } }),
    )
    .await;
    assert_ne!(read["result"]["isError"], true, "{read}");
    let before = done.load(Ordering::Relaxed);
    let sent = through_helper(url, token, session, tainted).await;
    // Its task is outside content, so its send waits for a person, its
    // proposal marked untrusted (RFC 0050), and nothing is sent.
    assert_eq!(sent["structuredContent"]["status"], "pending", "{sent}");
    assert_eq!(done.load(Ordering::Relaxed), before);
    let approvals: Value = http()
        .get(format!("{addr}/v1/approvals"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let approval = approvals["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == sent["structuredContent"]["approval_id"])
        .unwrap()
        .clone();
    assert_eq!(approval["untrusted"], true, "{approval}");
}

/// A run of a conversation: `task` in the thread `thread`.
async fn ask_in_thread(addr: &str, key: &str, agent: &str, thread: &str, task: &str) -> String {
    let r: Value = http()
        .post(format!("{addr}/v1/runs"))
        .bearer_auth(key)
        .header("Idempotency-Key", format!("ask-{thread}-{task}"))
        .json(&json!({ "agent_id": agent, "task": task, "labels": [format!("thread:{thread}")] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    r["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{r}"))
        .to_string()
}

/// A run of a conversation, waited for until it has ended.
async fn run_in_thread(addr: &str, key: &str, agent: &str, thread: &str, task: &str) -> Value {
    let id = ask_in_thread(addr, key, agent, thread, task).await;
    wait_run(addr, key, &id, |r| r["status"] == "ended").await
}

/// The project's warm sandboxes.
async fn warm_sandboxes(addr: &str, key: &str) -> Vec<Value> {
    let list: Value = http()
        .get(format!("{addr}/v1/warm-sandboxes"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    list["warm_sandboxes"].as_array().unwrap().clone()
}

/// Waits until `until` holds of the warm sandboxes, up to ten seconds.
async fn wait_warm(addr: &str, key: &str, until: impl Fn(&[Value]) -> bool) -> Vec<Value> {
    for _ in 0..500 {
        let list = warm_sandboxes(addr, key).await;
        if until(&list) {
            return list;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!(
        "the warm sandboxes never became as waited for: {:?}",
        warm_sandboxes(addr, key).await
    );
}

/// Waits until the fake has ended a session, up to ten seconds.
async fn wait_session_ended(fake: &common::Fake, session: &str) {
    for _ in 0..500 {
        if fake.ended(session) {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("session {session} never ended");
}

/// The agent's settings with `more` set beside them.
async fn set_agent(addr: &str, key: &str, agent: &str, more: Value) {
    let now: Value = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut settings = now["settings"].clone();
    for (k, v) in more.as_object().unwrap() {
        settings[k] = v.clone();
    }
    let r = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(key)
        .json(&settings)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK, "{}", r.text().await.unwrap());
}

/// RFC 0069 step 2: a conversation's second run takes the sandbox its
/// first left warm and reads its file; another conversation, a changed
/// setting and `warm: 0` each start fresh; a person ends one.
#[tokio::test]
async fn a_conversations_next_run_takes_its_warm_sandbox() {
    let fake = common::Fake::start().await;
    let (addr, key, db) = start_on_db().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;

    let first = run_in_thread(&addr, &key, &agent, "chat-1", "write-file notes.md").await;
    assert_eq!(first["outcome"], "done", "{first}");
    let session = first["session_id"].as_str().unwrap().to_string();
    let warm = wait_warm(&addr, &key, |l| l.len() == 1).await;
    assert_eq!(warm[0]["thread"], "thread:chat-1");
    assert_eq!(warm[0]["last_run_id"], first["id"]);
    assert_eq!(warm[0]["busy"], false);
    let manifest = fake.manifest(&session);
    assert_eq!(manifest["warm"]["quiet"], "5m", "{manifest}");
    assert_eq!(manifest["warm"]["life"], "60m", "{manifest}");

    // The next run of the conversation: a turn in the same session, which
    // finds the file, with tokens of its own.
    let second = run_in_thread(&addr, &key, &agent, "chat-1", "read-file notes.md").await;
    assert_eq!(second["outcome"], "done", "{second}");
    assert_eq!(second["warm_from"], first["id"], "{second}");
    assert_eq!(second["session_id"], first["session_id"]);
    assert_eq!(second["answer"], "found notes.md", "{second}");
    assert_eq!((fake.created(), fake.turns()), (1, 1));
    // Its page shows its own turn's events, and its cost alone.
    let events: Value = http()
        .get(format!(
            "{addr}/v1/runs/{}/events",
            second["id"].as_str().unwrap()
        ))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let kinds: Vec<&str> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["type"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"turn.started") && kinds.last() == Some(&"turn.ended"),
        "{kinds:?}"
    );
    assert!(!kinds.contains(&"session.started"), "{kinds:?}");
    assert_eq!(second["cost_usd"], common::COST, "{second}");
    let warm = wait_warm(&addr, &key, |l| l.len() == 1 && l[0]["turns"] == 2).await;
    assert_eq!(warm[0]["last_run_id"], second["id"]);

    // Another conversation starts fresh.
    let other = run_in_thread(&addr, &key, &agent, "chat-2", "read-file notes.md").await;
    assert_eq!(other["answer"], "missing notes.md", "{other}");
    assert!(other["warm_from"].is_null(), "{other}");
    assert_eq!(fake.created(), 2);

    // A changed setting ends the agent's warm sandboxes, and starts fresh.
    set_agent(&addr, &key, &agent, json!({ "warm": 10 })).await;
    wait_warm(&addr, &key, |l| l.is_empty()).await;
    wait_session_ended(&fake, &session).await;
    let after = run_in_thread(&addr, &key, &agent, "chat-1", "read-file notes.md again").await;
    assert_eq!(after["answer"], "missing notes.md", "{after}");
    assert!(after["warm_from"].is_null(), "{after}");
    assert_eq!(
        fake.manifest(after["session_id"].as_str().unwrap())["warm"]["quiet"],
        "10m"
    );

    // A person ends one.
    let warm = wait_warm(&addr, &key, |l| l.len() == 1).await;
    let id = warm[0]["id"].as_str().unwrap();
    let ended = http()
        .delete(format!("{addr}/v1/warm-sandboxes/{id}"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(ended.status(), StatusCode::NO_CONTENT);
    assert!(warm_sandboxes(&addr, &key).await.is_empty());
    wait_session_ended(&fake, after["session_id"].as_str().unwrap()).await;

    // `warm: 0` keeps none.
    set_agent(&addr, &key, &agent, json!({ "warm": 0 })).await;
    let cold = run_in_thread(&addr, &key, &agent, "chat-3", "write-file a.md").await;
    assert_eq!(cold["outcome"], "done", "{cold}");
    assert!(fake.manifest(cold["session_id"].as_str().unwrap())["warm"].is_null());
    assert!(warm_sandboxes(&addr, &key).await.is_empty());

    // Each step is in the audit chain, with its reason.
    let reasons: Vec<String> = connect(&db)
        .await
        .query(
            "SELECT action || ':' || data FROM agent_runtime.audit_events
             WHERE action LIKE 'sandbox.%' ORDER BY seq",
            &[],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| r.get(0))
        .collect();
    let has = |s: &str| reasons.iter().any(|r| r.contains(s));
    assert!(has("sandbox.kept") && has("sandbox.reused"), "{reasons:?}");
    assert!(
        has(r#""reason":"settings""#) && has(r#""reason":"person""#),
        "{reasons:?}"
    );
}

/// RFC 0069 step 2: the project's limit ends the oldest warm sandbox, and
/// the kill switch ends them all.
#[tokio::test]
async fn the_limit_and_the_kill_switch_end_warm_sandboxes() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let set: Value = http()
        .put(format!("{addr}/v1/warm-sandboxes/settings"))
        .bearer_auth(&key)
        .json(&json!({ "max_warm": 2 }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(set["max_warm"], 2);
    let mut sessions = Vec::new();
    for thread in ["a", "b", "c"] {
        let run = run_in_thread(&addr, &key, &agent, thread, "draft it").await;
        sessions.push(run["session_id"].as_str().unwrap().to_string());
        // Each is kept before the next asks.
        wait_warm(&addr, &key, |l| {
            l.iter().any(|w| w["last_run_id"] == run["id"])
        })
        .await;
    }
    let warm = warm_sandboxes(&addr, &key).await;
    let threads: Vec<&str> = warm.iter().map(|w| w["thread"].as_str().unwrap()).collect();
    assert_eq!(threads, ["thread:c", "thread:b"], "the oldest ended");
    wait_session_ended(&fake, &sessions[0]).await;

    let held = http()
        .post(format!("{addr}/v1/holds"))
        .bearer_auth(&key)
        .json(&json!({ "kind": "stop_all" }))
        .send()
        .await
        .unwrap();
    assert!(held.status().is_success());
    assert!(warm_sandboxes(&addr, &key).await.is_empty());
    for s in &sessions[1..] {
        wait_session_ended(&fake, s).await;
    }
}

/// RFC 0069 step 2: a run in a sandbox where an earlier run read outside
/// content is treated as having read some: its sending call is refused.
#[tokio::test]
async fn a_run_after_one_that_read_outside_content_sends_nothing() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;
    let secret: Value = http()
        .post(format!("{addr}/v1/webhook-secret"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let (app, done) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    for tool in [
        json!({ "name": "web.read", "kind": "webhook", "url": app, "outside": true }),
        json!({ "name": "posts.send", "kind": "webhook", "url": app, "sends": true }),
    ] {
        let added = http()
            .post(format!("{addr}/v1/tools"))
            .bearer_auth(&key)
            .json(&tool)
            .send()
            .await
            .unwrap();
        assert_eq!(added.status(), StatusCode::CREATED);
    }
    set_agent(
        &addr,
        &key,
        &agent,
        json!({ "tools": ["web.read", "posts.send"] }),
    )
    .await;
    let call = |url: String, token: String, session: String, name: &'static str| async move {
        mcp(
            &url,
            &token,
            &session,
            "tools/call",
            json!({ "name": name, "arguments": { "text": "Launch day" } }),
        )
        .await
        .1
    };

    // The first run reads a page, then completes.
    let first = ask_in_thread(&addr, &key, &agent, "chat-9", "linger over a page").await;
    let started = wait_run(&addr, &key, &first, |r| r["session_id"].is_string()).await;
    let session = started["session_id"].as_str().unwrap().to_string();
    let service = fake.manifest(&session)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    let read = call(url.clone(), token, session.clone(), "web.read").await;
    assert_ne!(read["result"]["isError"], true, "{read}");
    wait_run(&addr, &key, &first, |r| r["status"] == "ended").await;
    let warm = wait_warm(&addr, &key, |l| l.len() == 1).await;
    assert_eq!(warm[0]["outside"], true, "{warm:?}");

    // The next run of the conversation, in that sandbox, sends nothing.
    let second = ask_in_thread(&addr, &key, &agent, "chat-9", "hang on, then send").await;
    let started = wait_run(&addr, &key, &second, |r| r["session_id"].is_string()).await;
    assert_eq!(started["warm_from"], first);
    let turn = fake.turn_manifests(&session)[0]["tools"]["services"][0]["token"]
        .as_str()
        .unwrap()
        .to_string();
    let refused = call(url, turn, session, "posts.send").await;
    assert_eq!(refused["result"]["isError"], true, "{refused}");
    assert!(
        refused["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("read outside content"),
        "{refused}"
    );
    assert_eq!(done.load(Ordering::Relaxed), 1, "only the read was done");
    http()
        .post(format!("{addr}/v1/runs/{second}/stop"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    wait_run(&addr, &key, &second, |r| r["status"] == "ended").await;
    wait_warm(&addr, &key, |l| l.is_empty()).await;
}

/// A drafted connector, as `fella connectors draft` writes it, for the
/// fixture `name` of armory's tests.
async fn drafted_connector(name: &str) -> Value {
    let path = format!(
        "{}/../../armory/tests/fixtures/openapi/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let description: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let options = agent_armory::draft::Options {
        name: Some(name.into()),
        ..Default::default()
    };
    let d = agent_armory::draft::draft(&description, &options)
        .await
        .unwrap();
    json!({
        "connector": d.connector_toml,
        "provider": d.provider_toml,
        "notes": d.notes,
        "source": format!("{name}.json"),
    })
}

/// RFC 0070, section 2: a project keeps connectors of its own. A key
/// saves versions; only an admin's passkey session approves one, naming
/// its digest; a new version waits while the approved one stays.
#[tokio::test]
async fn a_projects_connector_is_saved_and_approved_by_an_admin() {
    use reqwest::Method;
    let (addr, key) = start().await;
    let session = signed_in_person(&addr, &key, "Ada").await;
    let send = |method: Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let res = r.send().await.unwrap();
            let status = res.status();
            let body = res.json::<Value>().await.unwrap_or(Value::Null);
            (status, body)
        }
    };

    let desk = drafted_connector("desk").await;

    // The server drafts the same files from the description sent, and
    // keeps nothing; a description it cannot draft is refused.
    let path = format!(
        "{}/../../armory/tests/fixtures/openapi/desk.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let description: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let (status, drafted) = send(
        Method::POST,
        "/v1/project-connectors/draft",
        &key,
        Some(json!({ "description": description, "name": "desk" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{drafted}");
    assert_eq!(drafted["connector"], desk["connector"]);
    assert_eq!(drafted["hosts"], json!(["api.desk.example"]));
    let (status, _) = send(
        Method::POST,
        "/v1/project-connectors/draft",
        &key,
        Some(json!({ "description": { "swagger": "2.0" } })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (_, listed) = send(Method::GET, "/v1/project-connectors", &key, None).await;
    assert_eq!(listed["connectors"], json!([]), "a draft is not kept");

    let (status, saved) = send(
        Method::POST,
        "/v1/project-connectors",
        &key,
        Some(desk.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");
    assert_eq!(saved["name"], "desk");
    assert_eq!(saved["version"], 1);
    assert_eq!(saved["approved_at"], Value::Null);
    assert_eq!(saved["hosts"], json!(["api.desk.example"]));
    assert!(saved["digest"].as_str().unwrap().starts_with("sha256:"));
    let send_reply = saved["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "send_reply")
        .unwrap();
    assert_eq!(send_reply["level"], "write");
    assert_eq!(send_reply["public"], true);
    assert!(!saved["notes"].as_array().unwrap().is_empty());

    // Added twice, or under a catalogue connector's name: refused.
    let (status, _) = send(
        Method::POST,
        "/v1/project-connectors",
        &key,
        Some(desk.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let mut github = desk.clone();
    github["connector"] = json!(desk["connector"].as_str().unwrap().replacen(
        "name = \"desk\"",
        "name = \"github\"",
        1
    ));
    let (status, refused) = send(Method::POST, "/v1/project-connectors", &key, Some(github)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");

    // Files that do not pass armory's checks are not kept.
    let mut broken = desk.clone();
    broken["connector"] = json!(
        desk["connector"]
            .as_str()
            .unwrap()
            .replace("https://api.desk.example/v1", "http://api.desk.example/v1")
    );
    let (status, refused) = send(Method::POST, "/v1/project-connectors", &key, Some(broken)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");

    // A key never approves, nor removes.
    let approval = json!({ "version": 1, "digest": saved["digest"] });
    let (status, _) = send(
        Method::POST,
        "/v1/project-connectors/desk/approve",
        &key,
        Some(approval.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(Method::DELETE, "/v1/project-connectors/desk", &key, None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // An admin approves the files they read, by digest.
    let wrong = json!({ "version": 1, "digest": "sha256:00" });
    let (status, _) = send(
        Method::POST,
        "/v1/project-connectors/desk/approve",
        &session,
        Some(wrong),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, approved) = send(
        Method::POST,
        "/v1/project-connectors/desk/approve",
        &session,
        Some(approval),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert!(
        approved["approved_by"]
            .as_str()
            .unwrap()
            .starts_with("person:")
    );

    // A new version waits; the approved one stays in use.
    let mut changed = desk.clone();
    changed["connector"] = json!(
        desk["connector"]
            .as_str()
            .unwrap()
            .replace("per_minute = 60", "per_minute = 30")
    );
    let (status, v2) = send(
        Method::PUT,
        "/v1/project-connectors/desk",
        &key,
        Some(changed.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{v2}");
    assert_eq!(v2["version"], 2);
    let (_, same) = send(
        Method::PUT,
        "/v1/project-connectors/desk",
        &key,
        Some(changed),
    )
    .await;
    assert_eq!(same["version"], 2, "the same files make no version");
    let (_, listed) = send(Method::GET, "/v1/project-connectors", &key, None).await;
    assert_eq!(listed["connectors"][0]["latest"], 2, "{listed}");
    assert_eq!(listed["connectors"][0]["approved"], 1, "{listed}");
    let (status, first) = send(
        Method::GET,
        "/v1/project-connectors/desk?version=1",
        &key,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["connector"], desk["connector"]);

    // Each change is in the audit chain.
    let (_, events) = send(Method::GET, "/v1/audit?limit=50", &key, None).await;
    let actions: Vec<&str> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["action"].as_str())
        .filter(|a| a.starts_with("project_connector."))
        .collect();
    assert_eq!(actions.len(), 3, "{actions:?}");

    let (status, _) = send(
        Method::DELETE,
        "/v1/project-connectors/desk",
        &session,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _) = send(Method::GET, "/v1/project-connectors/desk", &key, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// RFC 0070, section 2, and RFC 0059's first exit criterion: a drafted
/// connector, once an admin approves it, is a connection of the project
/// whose actions are called through the broker with the project's key,
/// here against the stand-in drafted from the same description. Removing
/// it removes its key, its connection and its tools.
#[tokio::test]
async fn an_approved_project_connector_is_called_through_the_broker() {
    use reqwest::Method;
    let path = format!(
        "{}/../../armory/tests/fixtures/openapi/desk.json",
        env!("CARGO_MANIFEST_DIR")
    );
    let description: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let stand_in = std::sync::Arc::new(agent_armory::stand_in::StandIn::new(&description).unwrap());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(agent_armory::stand_in::serve(stand_in, listener));

    let s = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (s.addr.as_str(), s.key.as_str());
    let session = signed_in_person(addr, key, "Ada").await;
    let (caller, _) = key_with(addr, key, "desk app", &["connectors:call"]).await;
    let send = |method: Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let res = r.send().await.unwrap();
            let status = res.status();
            let body = res.json::<Value>().await.unwrap_or(Value::Null);
            (status, body)
        }
    };
    let connected = || async {
        let (_, listed) = send(Method::GET, "/v1/connections", key, None).await;
        listed["connections"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "desk")
    };

    let desk = drafted_connector("desk").await;
    let secret = agent_armory::Manifest::parse(desk["connector"].as_str().unwrap())
        .unwrap()
        .connector
        .secrets[0]
        .clone();
    let (status, saved) = send(Method::POST, "/v1/project-connectors", key, Some(desk)).await;
    assert_eq!(status, StatusCode::CREATED, "{saved}");

    // Saved is not in use: no connection until an admin approves it.
    assert!(!connected().await);
    let key_path = format!("/v1/connectors/desk/secrets/{secret}");
    let given = json!({ "value": "desk-key" });
    let (status, _) = send(Method::PUT, &key_path, &session, Some(given.clone())).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let approval = json!({ "version": 1, "digest": saved["digest"] });
    let (status, approved) = send(
        Method::POST,
        "/v1/project-connectors/desk/approve",
        &session,
        Some(approval),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert!(connected().await);

    // Its key, its address and an application's allowed action, as for
    // any connector: the address a person sets is the stand-in's.
    let (status, set) = send(Method::PUT, &key_path, &session, Some(given)).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{set}");
    let (status, set) = send(
        Method::PUT,
        "/v1/connectors/desk/settings",
        &session,
        Some(json!({ "api": base })),
    )
    .await;
    assert!(status.is_success(), "{set}");
    let (status, allowed) = send(
        Method::PUT,
        "/v1/connections/desk/application-actions",
        &session,
        Some(json!({ "actions": ["desk.list_tickets"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{allowed}");
    let (status, done) = send(
        Method::POST,
        "/v1/connections/desk/calls",
        &caller,
        Some(json!({ "action": "desk.list_tickets", "input": {} })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{done}");

    // Removed: its key, its connection and its tools go with it.
    let (status, _) = send(
        Method::DELETE,
        "/v1/project-connectors/desk",
        &session,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert!(!connected().await);
    let names = runtime::broker::Client::new(&s.socket)
        .unwrap()
        .status()
        .await
        .unwrap()
        .names;
    assert!(!names.iter().any(|n| n.contains("-desk-")), "{names:?}");
}

/// RFC 0070, section 1: a service's domain looked up in the directory,
/// here a recorded APIs.guru listing served on this machine, and its
/// description fetched from there; a server with no directory refuses a
/// domain.
#[tokio::test]
async fn a_connector_is_drafted_from_a_services_domain() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let fixtures = format!("{}/../../armory/tests/fixtures", env!("CARGO_MANIFEST_DIR"));
    let read = |path: &str| std::fs::read_to_string(format!("{fixtures}/{path}")).unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/v2", listener.local_addr().unwrap());
    let files: std::collections::HashMap<String, String> = [
        ("/v2/desk.example.json", read("apis-guru/desk.example.json")),
        (
            "/v2/suite.example.json",
            read("apis-guru/suite.example.json"),
        ),
        (
            "/v2/specs/desk.example/1.4.0/openapi.json",
            read("openapi/desk.json"),
        ),
    ]
    .into_iter()
    .map(|(path, body)| (path.to_string(), body.replace("BASE", &base)))
    .collect();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut head = vec![0; 8192];
            let n = stream.read(&mut head).await.unwrap_or(0);
            let head = String::from_utf8_lossy(&head[..n]).to_string();
            let path = head.split_whitespace().nth(1).unwrap_or("/");
            let (status, body) = match files.get(path) {
                Some(b) => ("200 OK", b.clone()),
                None => ("404 Not Found", String::new()),
            };
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes()).await;
        }
    });

    let s = start_with_directory(&base).await;
    let draft = |body: Value| {
        let r = http()
            .post(format!("{}/v1/project-connectors/draft", s.addr))
            .bearer_auth(&s.key)
            .json(&body);
        async move {
            let res = r.send().await.unwrap();
            (
                res.status(),
                res.json::<Value>().await.unwrap_or(Value::Null),
            )
        }
    };
    let (status, drafted) = draft(json!({ "domain": "desk.example", "name": "desk" })).await;
    assert_eq!(status, StatusCode::OK, "{drafted}");
    let source = format!("{base}/specs/desk.example/1.4.0/openapi.json");
    assert_eq!(drafted["source"], json!(source));
    assert!(
        drafted["connector"]
            .as_str()
            .unwrap()
            .contains(&format!("# The description: {source}"))
    );
    assert_eq!(drafted["hosts"], json!(["api.desk.example"]));

    // Several APIs: named, until one is chosen.
    let (status, several) = draft(json!({ "domain": "suite.example" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(several.to_string().contains("--api"), "{several}");
    let (status, _) = draft(json!({ "domain": "nothing.example" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = draft(json!({ "domain": "desk.example", "description": {} })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // A server with no directory looks no domain up.
    let (addr, key) = start().await;
    let refused = http()
        .post(format!("{addr}/v1/project-connectors/draft"))
        .bearer_auth(&key)
        .json(&json!({ "domain": "desk.example" }))
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    let said: Value = refused.json().await.unwrap();
    assert!(said.to_string().contains("looks no domain up"), "{said}");
}

/// A project's files kept in a bucket (RFC 0072): a person gives its
/// settings and key, the bucket is reached once when it is chosen, and
/// the files pages work over it as over a folder, every key inside its
/// prefix.
#[tokio::test]
async fn a_projects_files_are_kept_in_a_bucket() {
    let (endpoint, objects) = common::s3::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;

    // Where the key is sent is a person's to set, never a key's; an
    // address with the bucket in it is refused.
    let settings = json!({ "endpoint": endpoint, "bucket": "desk-files",
                           "prefix": "team/files", "region": "test-region" });
    let path = "/v1/connectors/bucket/settings";
    let (status, _) = send(Method::PUT, path, key, Some(settings.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let wrong = json!({ "endpoint": format!("{endpoint}/desk-files"), "bucket": "desk-files" });
    let (status, why) = send(Method::PUT, path, &session, Some(wrong)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    let (status, set) = send(Method::PUT, path, &session, Some(settings)).await;
    assert_eq!(status, StatusCode::OK, "{set}");

    // Chosen with no key, or a wrong one: refused at once, nothing kept.
    let choose = || {
        send(
            Method::PUT,
            "/v1/knowledge",
            &session,
            Some(json!({ "place": "bucket" })),
        )
    };
    let (status, why) = choose().await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    assert!(why.to_string().contains("access_key_id"), "{why}");
    let give = |secret: &'static str, value: &'static str| {
        http()
            .put(format!("{addr}/v1/connectors/bucket/secrets/{secret}"))
            .bearer_auth(session.clone())
            .json(&json!({ "value": value }))
            .send()
    };
    for (secret, value) in [
        ("access_key_id", "wrong-id"),
        ("secret_access_key", "s3cret"),
    ] {
        assert_eq!(
            give(secret, value).await.unwrap().status(),
            StatusCode::NO_CONTENT
        );
    }
    let (status, why) = choose().await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    assert!(why.to_string().contains("could not be reached"), "{why}");
    let (_, store) = send(Method::GET, "/v1/knowledge", key, None).await;
    assert_ne!(store["place"], "bucket", "{store}");
    assert_eq!(
        give("access_key_id", "test-id").await.unwrap().status(),
        StatusCode::NO_CONTENT
    );
    let (status, store) = choose().await;
    assert_eq!(status, StatusCode::OK, "{store}");

    // Saved twice, an earlier copy kept; read back, listed, moved with
    // its history; an upload under a taken name numbered.
    for text in ["# Plan\nOne.\n", "# Plan\nTwo.\n"] {
        let (status, saved) = send(
            Method::PUT,
            "/v1/files/text",
            key,
            Some(json!({ "path": "Notes/plan.md", "text": text })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
    }
    let (_, now) = send(Method::GET, "/v1/files/text?path=Notes/plan.md", key, None).await;
    assert_eq!(now["text"], "# Plan\nTwo.\n", "{now}");
    let (_, listed) = send(
        Method::GET,
        "/v1/files/versions?path=Notes/plan.md",
        key,
        None,
    )
    .await;
    assert_eq!(listed["versions"].as_array().unwrap().len(), 1, "{listed}");
    let (status, moved) = send(
        Method::POST,
        "/v1/files/move",
        key,
        Some(json!({ "from": "Notes/plan.md", "to": "Notes/Put aside/plan.md" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    let (_, listed) = send(
        Method::GET,
        "/v1/files/versions?path=Notes/Put%20aside/plan.md",
        key,
        None,
    )
    .await;
    assert_eq!(listed["versions"].as_array().unwrap().len(), 1, "{listed}");
    for expected in ["brief.pdf", "brief (2).pdf"] {
        let r = http()
            .post(format!("{addr}/v1/files/upload"))
            .query(&[("folder", "Notes"), ("name", "brief.pdf")])
            .bearer_auth(key)
            .body("%PDF-1.7")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::CREATED);
        assert_eq!(
            r.json::<Value>().await.unwrap()["path"],
            format!("Notes/{expected}")
        );
    }
    let (_, notes) = send(Method::GET, "/v1/files?folder=Notes", key, None).await;
    let names: Vec<&str> = notes["files"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f["name"].as_str())
        .collect();
    assert_eq!(names, ["brief (2).pdf", "brief.pdf"], "{notes}");
    assert_eq!(notes["folders"][0]["name"], "Put aside", "{notes}");

    // Every key the project reached is inside its prefix.
    let keys: Vec<String> = objects.lock().unwrap().keys().cloned().collect();
    assert!(
        keys.iter().all(|k| k.starts_with("team/files/")),
        "{keys:?}"
    );
    assert!(
        keys.contains(&"team/files/Notes/Put aside/plan.md".to_string()),
        "{keys:?}"
    );
}

/// RFC 0072 step 3: a project's files in a real bucket, through a server
/// started apart from the test, as on a Linux machine in Docker. Ignored
/// unless asked for: `cargo test -p agentfellows-server --test api --
/// --ignored files_in_a_live_bucket`, with
///
/// - `FELLA_LIVE_ADDR`, the server, and `FELLA_LIVE_KEY`, its project's
///   API key; the server's `FELLA_ORIGIN` is `http://localhost:7080`, the
///   origin these tests' passkeys are made for;
/// - `FELLA_LIVE_FAKE_ADDR`, where the stand-in agent-workspace listens,
///   which the server's `FELLA_SERVICES` names as `AW_FAKE_KEY`, its key
///   `fake-aw-key`;
/// - `R2_ENDPOINT`, `R2_BUCKET`, `R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY`.
///
/// Everything is kept under a new folder of the bucket, named for the run.
#[tokio::test]
#[ignore]
async fn files_in_a_live_bucket() {
    let env = |n: &str| std::env::var(n).unwrap_or_else(|_| panic!("{n} is not set"));
    let (addr, key) = (env("FELLA_LIVE_ADDR"), env("FELLA_LIVE_KEY"));
    let (addr, key) = (addr.as_str(), key.as_str());
    let prefix = chrono::Utc::now()
        .format("fella-live-%Y%m%d-%H%M%S")
        .to_string();
    println!("the run's folder in the bucket: {prefix}");
    let fake = common::Fake::start().await;
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: reqwest::Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    use reqwest::Method;

    // As the console's form does: the settings, the keys, then the
    // bucket chosen. A wrong secret is refused when it is chosen.
    let settings = json!({ "endpoint": env("R2_ENDPOINT"), "bucket": env("R2_BUCKET"),
                           "prefix": prefix, "region": "auto" });
    let (status, set) = send(
        Method::PUT,
        "/v1/connections/bucket/settings",
        &session,
        Some(settings),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{set}");
    let give = |secret: &str, value: String| {
        send(
            Method::PUT,
            &format!("/v1/connections/bucket/secrets/{secret}"),
            &session,
            Some(json!({ "value": value })),
        )
    };
    give("access_key_id", env("R2_ACCESS_KEY_ID")).await;
    give("secret_access_key", "0".repeat(64)).await;
    let choose = || {
        send(
            Method::PUT,
            "/v1/knowledge",
            &session,
            Some(json!({ "place": "bucket" })),
        )
    };
    let (status, why) = choose().await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    println!("a wrong secret: {}", why["error"]["message"]);
    give("secret_access_key", env("R2_SECRET_ACCESS_KEY")).await;
    let (status, store) = choose().await;
    assert_eq!(status, StatusCode::OK, "{store}");
    println!("chosen: {store}");

    // A person's notes: saved twice, an earlier copy kept and put back;
    // an upload under a taken name numbered.
    for text in ["# Plan\nShip on Friday.\n", "# Plan\nShip on Thursday.\n"] {
        let (status, saved) = send(
            Method::PUT,
            "/v1/files/text",
            key,
            Some(json!({ "path": "Notes/plan.md", "text": text })),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
    }
    send(
        Method::PUT,
        "/v1/files/text",
        key,
        Some(json!({ "path": "Notes/diary.md", "text": "# Diary\nPrivate.\n" })),
    )
    .await;
    let (_, listed) = send(
        Method::GET,
        "/v1/files/versions?path=Notes/plan.md",
        key,
        None,
    )
    .await;
    let versions = listed["versions"].as_array().unwrap().clone();
    assert_eq!(versions.len(), 1, "{listed}");
    let (status, _) = send(
        Method::POST,
        "/v1/files/restore",
        key,
        Some(json!({ "path": "Notes/plan.md", "version": versions[0]["version"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, now) = send(Method::GET, "/v1/files/text?path=Notes/plan.md", key, None).await;
    assert_eq!(now["text"], "# Plan\nShip on Friday.\n", "put back");
    for expected in ["brief.pdf", "brief (2).pdf"] {
        let r = http()
            .post(format!("{addr}/v1/files/upload"))
            .query(&[("folder", "Notes"), ("name", "brief.pdf")])
            .bearer_auth(key)
            .body("%PDF-1.7 a brief")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::CREATED);
        assert_eq!(
            r.json::<Value>().await.unwrap()["path"],
            format!("Notes/{expected}")
        );
    }

    // An agent, given the plan alone, reads it and not the diary, and
    // saves a note of its own.
    for t in ["knowledge_read", "knowledge_save", "knowledge_search"] {
        send(
            Method::POST,
            "/v1/tools",
            key,
            Some(json!({ "name": t, "kind": "library" })),
        )
        .await;
    }
    let agent = agent_on(addr, key, &fake, 5.0).await;
    let profile = send(Method::GET, &format!("/v1/agents/{agent}"), key, None)
        .await
        .1["settings"]["profile_id"]
        .clone();
    let (status, why) = send(
        Method::PUT,
        &format!("/v1/agents/{agent}/settings"),
        key,
        Some(
            json!({ "instructions": "Plan.", "profile_id": profile, "model": "qwen2.5:7b",
                     "daily_budget_usd": 5.0,
                     "tools": ["knowledge_read", "knowledge_save", "knowledge_search"] }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    let (status, shared) = send(
        Method::PUT,
        "/v1/files/shares",
        &session,
        Some(json!({ "folder": "Notes/plan.md", "member": { "kind": "agent", "id": agent }, "role": "read" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{shared}");
    let run = ask_run(addr, key, &agent, "Read the plan; hang on.").await;
    let run = wait_run(addr, key, &run, |r| r["session_id"].is_string()).await;
    let session_id = run["session_id"].as_str().unwrap().to_string();
    let service = fake.manifest(&session_id)["tools"]["services"][0].clone();
    let (url, token) = (
        service["url"].as_str().unwrap().to_string(),
        service["token"].as_str().unwrap().to_string(),
    );
    let call = |name: &str, arguments: Value| {
        let params = json!({ "name": name, "arguments": arguments });
        let (url, token, session_id) = (url.clone(), token.clone(), session_id.clone());
        async move { mcp(&url, &token, &session_id, "tools/call", params).await.1["result"].clone() }
    };
    let plan = call("knowledge_read", json!({ "path": "Notes/plan.md" })).await;
    assert_eq!(
        plan["structuredContent"]["text"], "# Plan\nShip on Friday.\n",
        "{plan}"
    );
    let diary = call("knowledge_read", json!({ "path": "Notes/diary.md" })).await;
    assert_eq!(diary["isError"], true, "{diary}");
    let saved = call(
        "knowledge_save",
        json!({ "name": "summary.md", "text": "# Summary\nThe plan ships on Friday.\n" }),
    )
    .await;
    assert_ne!(saved["isError"], true, "{saved}");
    let own_note = saved["structuredContent"]["path"]
        .as_str()
        .unwrap_or_else(|| panic!("{saved}"))
        .to_string();
    let found = call("knowledge_search", json!({ "query": "Friday" })).await;
    assert_ne!(found["isError"], true, "{found}");
    println!("the agent's search: {}", found["structuredContent"]);

    // Moved aside with its history; listed from the bucket.
    let (status, moved) = send(
        Method::POST,
        "/v1/files/move",
        key,
        Some(json!({ "from": "Notes/plan.md", "to": "Notes/Put aside/plan.md" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{moved}");
    let (_, listed) = send(
        Method::GET,
        "/v1/files/versions?path=Notes/Put%20aside/plan.md",
        key,
        None,
    )
    .await;
    assert_eq!(listed["versions"].as_array().unwrap().len(), 2, "{listed}");
    let (_, notes) = send(Method::GET, "/v1/files?folder=Notes", key, None).await;
    println!("Notes: {notes}");

    // The bucket itself, read apart from the server: the run's keys.
    use agent_fs::Backend;
    let bucket = agent_fs::S3::new(agent_fs::Bucket {
        endpoint: env("R2_ENDPOINT"),
        bucket: env("R2_BUCKET"),
        prefix: prefix.clone(),
        region: "auto".into(),
        access_key_id: env("R2_ACCESS_KEY_ID"),
        secret_access_key: env("R2_SECRET_ACCESS_KEY"),
    })
    .unwrap();
    for path in [
        "Notes/Put aside/plan.md",
        "Notes/diary.md",
        "Notes/brief (2).pdf",
        own_note.as_str(),
    ] {
        let info = bucket
            .info(&agent_fs::Rel::parse(path).unwrap())
            .await
            .unwrap_or_else(|e| panic!("{path} in the bucket: {e}"));
        println!("in the bucket: {prefix}/{path}, {:?} bytes", info.size);
    }
}

// RFC 0074 step 3: an agent shows a canvas with the tool `show`.

/// The settings of an agent, changed by `edit` and saved as its next revision.
async fn revise_agent(addr: &str, key: &str, agent: &str, edit: impl FnOnce(&mut Value)) -> Value {
    let got: Value = http()
        .get(format!("{addr}/v1/agents/{agent}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut settings = got["settings"].clone();
    edit(&mut settings);
    let revised = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(key)
        .json(&settings)
        .send()
        .await
        .unwrap();
    assert_eq!(
        revised.status(),
        StatusCode::OK,
        "{}",
        revised.text().await.unwrap()
    );
    revised.json().await.unwrap()
}

/// An agent of the fake whose runs show canvases.
async fn canvas_agent(addr: &str, key: &str, fake: &common::Fake) -> String {
    let agent = agent_on(addr, key, fake, 5.0).await;
    revise_agent(addr, key, &agent, |s| s["canvas"] = json!("on")).await;
    agent
}

/// A run's gateway: where and how it calls its tools, once its session has
/// started.
struct Gateway {
    url: String,
    token: String,
    session: String,
}

impl Gateway {
    async fn of(addr: &str, key: &str, fake: &common::Fake, run: &str) -> Gateway {
        let running = wait_run(addr, key, run, |r| r["session_id"].is_string()).await;
        let session = running["session_id"].as_str().unwrap().to_string();
        let service = fake.manifest(&session)["tools"]["services"][0].clone();
        Gateway {
            url: service["url"].as_str().unwrap().to_string(),
            token: service["token"].as_str().unwrap().to_string(),
            session,
        }
    }

    async fn names(&self) -> Vec<String> {
        let (_, listed) = mcp(
            &self.url,
            &self.token,
            &self.session,
            "tools/list",
            json!({}),
        )
        .await;
        listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_string())
            .collect()
    }

    /// A call of `name` with `arguments` written as `text`, in that key
    /// order, as an agent's harness sends it.
    async fn call_text(&self, name: &str, arguments: &str) -> Value {
        let body = format!(
            r#"{{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{{"name":"{name}","arguments":{arguments}}}}}"#
        );
        let r = http()
            .post(format!("{}/mcp", self.url))
            .bearer_auth(&self.token)
            .header(runtime::gateway::SESSION_HEADER, &self.session)
            .header("content-type", "application/json")
            .body(body)
            .send()
            .await
            .unwrap();
        r.json::<Value>().await.unwrap()["result"].clone()
    }

    async fn call(&self, name: &str, arguments: &Value) -> Value {
        self.call_text(name, &arguments.to_string()).await
    }

    async fn show(&self, answer: &Value) -> Value {
        self.call("show", answer).await
    }
}

/// What a tool's answer said, whether it worked or not.
fn said(result: &Value) -> String {
    result["content"][0]["text"].as_str().unwrap().to_string()
}

fn one_text(words: &str) -> Value {
    json!({ "blocks": [{ "component": "Text", "text": words }] })
}

/// A canvas with a question on it.
fn one_question() -> Value {
    json!({ "blocks": [
        { "component": "Text", "text": "One choice to make." },
        { "component": "Decision", "question": "Which database should we use?",
          "options": [
              { "id": "pg", "title": "Postgres", "summary": "It scales." },
              { "id": "lite", "title": "SQLite", "summary": "It is simple." }],
          "recommended": "pg", "why": "It will grow." }
    ] })
}

async fn get_json(addr: &str, key: &str, path: &str) -> Value {
    http()
        .get(format!("{addr}{path}"))
        .bearer_auth(key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap()
}

/// RFC 0074 section 4: a call that fails the catalog's check is answered
/// with what to fix and nothing is kept; the call made again, whole, is
/// kept, with its text form and its messages. The run's events carry the
/// canvas under a key that never changes, in the place of the `show` call;
/// the canvas is read back over `/v1`; and `canvas.shown` is in the audit
/// chain without any of its words. The agent was given the catalog's
/// instructions right after its own.
#[tokio::test]
async fn a_bad_canvas_is_repaired_and_the_good_one_is_kept() {
    let fake = common::Fake::start().await;
    let (addr, key, db_url) = start_on_db().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let run = ask_run(&addr, &key, &agent, "hang on a plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;

    // The tool is listed with the catalog's whole schema, and the prompt
    // has the catalog's instructions straight after the agent's own.
    let (_, listed) = mcp(
        &gateway.url,
        &gateway.token,
        &gateway.session,
        "tools/list",
        json!({}),
    )
    .await;
    let tool = listed["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "show")
        .unwrap_or_else(|| panic!("{listed}"))
        .clone();
    assert!(
        tool["inputSchema"]["$defs"]["Decision"].is_object(),
        "{tool}"
    );
    assert!(tool["inputSchema"].get("$id").is_none(), "{tool}");
    let prompt = fake.prompt(&gateway.session);
    assert!(
        prompt.starts_with("Draft posts.\n\n# Showing results with agent-canvas"),
        "{}",
        &prompt[..200.min(prompt.len())]
    );

    // A block the catalog does not have: sent back with what to fix.
    let bad = gateway
        .show(&json!({ "blocks": [{ "component": "Poem", "text": "Roses." }] }))
        .await;
    assert_eq!(bad["isError"], true, "{bad}");
    assert!(said(&bad).contains("call show again"), "{bad}");
    assert!(said(&bad).contains("blocks[0]"), "{bad}");
    let none = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases")).await;
    assert_eq!(none["canvases"], json!([]), "nothing kept: {none}");

    // The whole answer again, with a question on it.
    let good = gateway.show(&one_question()).await;
    assert_ne!(good["isError"], true, "{good}");
    let told = &good["structuredContent"];
    assert_eq!((&told["canvas"], &told["shown"]), (&json!(1), &json!(true)));
    assert!(
        told["message"].as_str().unwrap().contains("woken"),
        "{told}"
    );

    // A second canvas, a plain one, is number 2.
    let second = gateway.show(&one_text("And a note.")).await;
    assert_eq!(second["structuredContent"]["canvas"], 2, "{second}");

    let listed = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases")).await;
    let canvases = listed["canvases"].as_array().unwrap();
    assert_eq!(canvases.len(), 2, "{listed}");
    let first = &canvases[0];
    assert_eq!(first["n"], 1);
    assert_eq!(first["surfaceId"], "canvas_1");
    assert_eq!(
        first["catalogId"],
        "https://agentfellows.dev/canvas/catalogs/results/v2/catalog.json"
    );
    assert_eq!(
        (&first["fallback"], &first["outside"]),
        (&json!(false), &json!(false))
    );
    assert_eq!(first["answers"], json!({}));
    assert_eq!(first["answer"], one_question());
    assert!(
        first["text"]
            .as_str()
            .unwrap()
            .contains("Which database should we use?")
    );
    assert_eq!(
        first["messages"][0]["createSurface"]["surfaceId"],
        "canvas_1"
    );
    assert_eq!(
        first["messages"][1]["updateComponents"]["components"][0]["id"],
        "root"
    );
    let one = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases/2")).await;
    assert_eq!(one["id"], canvases[1]["id"], "{one}");
    let missing = http()
        .get(format!("{addr}/v1/runs/{run}/canvases/3"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(missing.status(), StatusCode::NOT_FOUND);

    // The events: the canvases in the place of their calls, each under its
    // own key, which asking again does not change. The refused call and
    // its repair are not drawn as tool calls.
    let events = get_json(&addr, &key, &format!("/v1/runs/{run}/ag-ui")).await;
    let keys: Vec<String> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["key"].as_str().unwrap().to_string())
        .collect();
    let (id1, id2) = (
        canvases[0]["id"].as_str().unwrap(),
        canvases[1]["id"].as_str().unwrap(),
    );
    assert_eq!(
        &keys[..3],
        &[
            "run.started".to_string(),
            format!("canvas.{id1}"),
            format!("canvas.{id2}")
        ],
        "{keys:?}"
    );
    assert!(keys.iter().all(|k| !k.starts_with("call.")), "{keys:?}");
    let event = &events["events"][1]["event"];
    assert_eq!(
        (&event["type"], &event["name"]),
        (&json!("CUSTOM"), &json!("canvas"))
    );
    let value = &event["value"];
    assert_eq!(value["id"], id1);
    assert_eq!(value["surfaceId"], "canvas_1");
    assert_eq!(value["messages"], first["messages"]);
    assert_eq!(value["text"], first["text"]);
    assert_eq!(value["answers"], json!({}));
    assert!(value.get("answer").is_none(), "{value}");
    let again = get_json(&addr, &key, &format!("/v1/runs/{run}/ag-ui")).await;
    let keys_again: Vec<&str> = again["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["key"].as_str().unwrap())
        .collect();
    assert_eq!(keys_again[..3], keys[..3]);

    // The question was listed by itself, from the checked answer.
    let db = connect(&db_url).await;
    let rows = db
        .query(
            "SELECT block, kind, question, recommended, options FROM agent_runtime.canvas_questions
             WHERE canvas_id::text = $1",
            &[&id1],
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    let (block, kind, question, recommended, options): (
        String,
        String,
        String,
        Option<String>,
        Value,
    ) = (
        rows[0].get(0),
        rows[0].get(1),
        rows[0].get(2),
        rows[0].get(3),
        rows[0].get(4),
    );
    assert_eq!((block.as_str(), kind.as_str()), ("decision_1", "decide"));
    assert_eq!(question, "Which database should we use?");
    assert_eq!(recommended.as_deref(), Some("pg"));
    assert_eq!(
        options,
        json!([{ "id": "pg", "title": "Postgres" }, { "id": "lite", "title": "SQLite" }])
    );

    // The audit chain has the canvases and none of their words.
    let audit = get_json(&addr, &key, "/v1/audit?limit=100").await;
    let shown: Vec<&Value> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "canvas.shown")
        .collect();
    assert_eq!(shown.len(), 2, "{audit}");
    // Newest first.
    assert_eq!(shown[1]["actor"]["kind"], "agent");
    assert_eq!(shown[1]["data"]["run_id"], run.as_str());
    assert_eq!(shown[1]["data"]["questions"], 1);
    assert_eq!(shown[0]["data"]["questions"], 0);
    assert!(
        !audit.to_string().contains("Which database"),
        "no words in the chain"
    );
    // The three calls are in the chain as calls, the first refused to be repaired.
    let calls: Vec<&Value> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "tool.called" && e["data"]["tool"] == "show")
        .collect();
    assert_eq!(calls.len(), 3, "{audit}");
    assert!(
        calls.iter().any(|e| e["data"]["rule"] == "canvas-repair"),
        "{calls:?}"
    );
}

/// RFC 0074 section 4: a call that fails twice in a row is kept as a canvas
/// of the agent's words as plain text, marked `fallback`, read in the order
/// the agent wrote them; the agent is told, and the next call it makes is a
/// first try again.
#[tokio::test]
async fn a_canvas_that_fails_twice_is_kept_as_the_agents_words() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let run = ask_run(&addr, &key, &agent, "hang on a plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;

    // `title` is written before `text`; sorted by name, `text` would be first.
    let broken =
        r#"{"blocks":[{"title":"Written first.","text":"Written second.","component":"Poem"}]}"#;
    let first = gateway.call_text("show", broken).await;
    assert_eq!(first["isError"], true, "{first}");
    assert!(said(&first).contains("call show again"), "{first}");
    let second = gateway.call_text("show", broken).await;
    assert_ne!(second["isError"], true, "kept as text: {second}");
    let told = &second["structuredContent"];
    assert_eq!(
        (&told["canvas"], &told["fallback"]),
        (&json!(1), &json!(true))
    );
    assert!(
        told["message"].as_str().unwrap().contains("plain text"),
        "{told}"
    );

    let canvas = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases/1")).await;
    assert_eq!(canvas["fallback"], true, "{canvas}");
    let text = canvas["text"].as_str().unwrap();
    assert!(
        text.find("Written first.").unwrap() < text.find("Written second.").unwrap(),
        "in the order written: {text}"
    );
    assert_eq!(canvas["answer"]["blocks"][0]["component"], "Text");
    let events = get_json(&addr, &key, &format!("/v1/runs/{run}/ag-ui")).await;
    assert_eq!(
        events["events"][1]["event"]["value"]["fallback"], true,
        "{events}"
    );

    // A bad call after a fallback is a first try: sent back, not kept.
    let again = gateway.call_text("show", broken).await;
    assert_eq!(again["isError"], true, "{again}");
    // Then a good one is a canvas of its own; the fallback stays.
    let good = gateway.show(&one_text("Fine.")).await;
    assert_eq!(good["structuredContent"]["canvas"], 2, "{good}");
    let all = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases")).await;
    assert_eq!(all["canvases"].as_array().unwrap().len(), 2, "{all}");

    // A call that is not even an object takes the same road: sent back first.
    let odd = gateway.call_text("show", r#""just words""#).await;
    assert_eq!(odd["isError"], true, "{odd}");
    assert!(said(&odd).contains("call show again"), "{odd}");
}

/// RFC 0074 section 2: a subagent is not given `show`, and a run given its
/// own tools has it only when it names it and its agent has `canvas` on.
#[tokio::test]
async fn only_runs_that_may_show_are_given_show() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    // A tool of the project's own, so a subagent has a gateway at all.
    let added = http()
        .post(format!("{addr}/v1/tools"))
        .bearer_auth(&key)
        .json(
            &json!({ "name": "notes.add", "kind": "webhook", "url": "https://example.com/hook",
                       "description": "Adds a note." }),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(added.status(), StatusCode::CREATED);
    revise_agent(&addr, &key, &agent, |s| s["tools"] = json!(["notes.add"])).await;

    // A subagent of an agent with canvas on has no `show`, and its call is refused.
    let parent = ask_run(&addr, &key, &agent, "hang on the plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &parent).await;
    assert!(gateway.names().await.contains(&"show".to_string()));
    assert!(gateway.names().await.contains(&"subagent_run".to_string()));
    let (url, token, session) = (
        gateway.url.clone(),
        gateway.token.clone(),
        gateway.session.clone(),
    );
    let started = tokio::spawn(async move {
        let params =
            json!({ "name": "subagent_run", "arguments": { "task": "linger over a piece" } });
        mcp(&url, &token, &session, "tools/call", params).await
    });
    let mut child = None;
    for _ in 0..250 {
        let children = get_json(&addr, &key, &format!("/v1/runs?parent_run_id={parent}")).await;
        if let Some(c) = children["runs"][0]
            .as_object()
            .filter(|c| c["session_id"].is_string())
        {
            child = Some(c["id"].as_str().unwrap().to_string());
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    let child = child.expect("the subagent started");
    let theirs = Gateway::of(&addr, &key, &fake, &child).await;
    assert_eq!(theirs.names().await, vec!["notes.add".to_string()]);
    let refused = theirs.show(&one_text("Mine.")).await;
    assert_eq!(refused["isError"], true, "{refused}");
    assert!(
        said(&refused).contains("may not use the tool show"),
        "{refused}"
    );
    let prompt = fake.prompt(&theirs.session);
    assert!(
        !prompt.contains("Showing results with agent-canvas"),
        "no instructions for it"
    );
    started.await.unwrap();

    // Its own tools: `show` when it names it, none when it does not.
    let ask = |tools: Value| {
        let (addr, key, agent) = (addr.clone(), key.clone(), agent.clone());
        async move {
            http()
                .post(format!("{addr}/v1/runs"))
                .bearer_auth(&key)
                .json(&json!({ "agent_id": agent, "task": "hang on this", "tools": tools }))
                .send()
                .await
                .unwrap()
        }
    };
    let named = ask(json!(["show"])).await;
    assert_eq!(
        named.status(),
        StatusCode::CREATED,
        "{}",
        named.text().await.unwrap()
    );
    let named: Value = named.json().await.unwrap();
    let theirs = Gateway::of(&addr, &key, &fake, named["id"].as_str().unwrap()).await;
    assert_eq!(theirs.names().await, vec!["show".to_string()]);

    // An agent with canvas off has no `show` to name.
    revise_agent(&addr, &key, &agent, |s| s["canvas"] = json!("off")).await;
    let refused = ask(json!(["show"])).await;
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert!(refused.text().await.unwrap().contains("show is not one of"),);
}

/// RFC 0074 section 5: a conversation's next run is given the text form of
/// each canvas the earlier run showed, so an agent woken later remembers
/// what it showed and asked.
#[tokio::test]
async fn a_conversations_next_run_is_given_the_canvas() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let first = ask_labelled(
        &addr,
        &key,
        &agent,
        "linger over the choice",
        &["thread:plan"],
    )
    .await;
    let gateway = Gateway::of(&addr, &key, &fake, &first).await;
    let shown = gateway.show(&one_question()).await;
    assert_ne!(shown["isError"], true, "{shown}");
    wait_run(&addr, &key, &first, |r| r["status"] == "ended").await;

    let canvas = get_json(&addr, &key, &format!("/v1/runs/{first}/canvases/1")).await;
    let text = canvas["text"].as_str().unwrap().to_string();
    let next = ask_labelled(&addr, &key, &agent, "What did I ask?", &["thread:plan"]).await;
    let ran = wait_run(&addr, &key, &next, |r| r["status"] == "ended").await;
    let prompt = fake.prompt(ran["session_id"].as_str().unwrap());
    assert!(prompt.contains("## The conversation so far"), "{prompt}");
    assert!(
        prompt.contains(&format!("You showed this on a canvas:\n{text}")),
        "{prompt}"
    );
    assert!(prompt.contains("Which database should we use?"), "{prompt}");
}

/// RFC 0074 section 11: a call over 256 KB is refused with the reason; a run
/// keeps at most 20 canvases and 1 MB of them, and is told to answer in text.
#[tokio::test]
async fn canvases_are_limited_in_size_and_number() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let words = |blocks: usize| {
        let block = json!({ "component": "Text", "text": "a".repeat(10_000) });
        json!({ "blocks": vec![block; blocks] })
    };

    let run = ask_run(&addr, &key, &agent, "hang on the big ones").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;
    let over = gateway.show(&words(27)).await;
    assert_eq!(over["isError"], true, "{over}");
    assert!(said(&over).contains("at most 256 KB"), "{over}");
    // Four of 250 KB fit under 1 MB; the fifth would not.
    for n in 1..=4 {
        let kept = gateway.show(&words(25)).await;
        assert_eq!(kept["structuredContent"]["canvas"], n, "{kept}");
    }
    let too_much = gateway.show(&words(25)).await;
    assert_eq!(too_much["isError"], true, "{too_much}");
    assert!(said(&too_much).contains("answer in text"), "{too_much}");
    assert!(said(&too_much).contains("1024 KB"), "{too_much}");
    let kept = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases")).await;
    assert_eq!(kept["canvases"].as_array().unwrap().len(), 4, "{kept}");

    // Twenty small ones, then no more.
    let other = ask_run(&addr, &key, &agent, "hang on the many").await;
    let gateway = Gateway::of(&addr, &key, &fake, &other).await;
    for n in 1..=20 {
        let kept = gateway.show(&one_text(&format!("Note {n}."))).await;
        assert_eq!(kept["structuredContent"]["canvas"], n, "{kept}");
    }
    let twenty_first = gateway.show(&one_text("One more.")).await;
    assert_eq!(twenty_first["isError"], true, "{twenty_first}");
    assert!(
        said(&twenty_first).contains("20 canvases"),
        "{twenty_first}"
    );
    assert!(
        said(&twenty_first).contains("answer in text"),
        "{twenty_first}"
    );
}

/// RFC 0074 section 3: `canvas: on` is saved as the newest catalog and `off`
/// as none, a catalog the server does not have is refused, and a run reads
/// the setting of its own revision: turning it off leaves a run going with
/// its tool, and a run started after has none.
#[tokio::test]
async fn the_canvas_setting_is_checked_and_pinned_to_the_revision() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = agent_on(&addr, &key, &fake, 5.0).await;

    let on = revise_agent(&addr, &key, &agent, |s| s["canvas"] = json!("on")).await;
    assert_eq!(on["settings"]["canvas"], "results/v2", "{on}");
    let revision = on["revision"].as_i64().unwrap();
    let bad = http()
        .put(format!("{addr}/v1/agents/{agent}/settings"))
        .bearer_auth(&key)
        .json(&{
            let mut s = on["settings"].clone();
            s["canvas"] = json!("results/v9");
            s
        })
        .send()
        .await
        .unwrap();
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let said_so = bad.text().await.unwrap();
    assert!(
        said_so.contains("canvas") && said_so.contains("results/v2"),
        "{said_so}"
    );

    let before = ask_run(&addr, &key, &agent, "hang on this").await;
    let had = Gateway::of(&addr, &key, &fake, &before).await;
    assert!(had.names().await.contains(&"show".to_string()));

    let off = revise_agent(&addr, &key, &agent, |s| s["canvas"] = json!("off")).await;
    assert!(off["settings"].get("canvas").is_none(), "{off}");
    assert_eq!(off["revision"].as_i64().unwrap(), revision + 1);
    // The run going keeps its revision, and so its tool and its catalog.
    assert!(had.names().await.contains(&"show".to_string()));
    assert_eq!(
        had.show(&one_text("Still here.")).await["structuredContent"]["canvas"],
        1
    );
    // One asked for after has none, and no instructions for it.
    let after = ask_run(&addr, &key, &agent, "hang on that").await;
    let fresh = Gateway::of(&addr, &key, &fake, &after).await;
    assert!(!fresh.names().await.contains(&"show".to_string()));
    assert!(
        !fake
            .prompt(&fresh.session)
            .contains("Showing results with agent-canvas")
    );
}

/// RFC 0074 section 6: canvases hold a run's words, so a key without
/// `runs:read` and a viewer's session do not read them.
#[tokio::test]
async fn canvases_are_read_with_runs_read_and_not_by_a_viewer() {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let run = ask_run(&addr, &key, &agent, "hang on a plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;
    gateway.show(&one_text("Hello.")).await;

    let keyed: Value = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .json(&json!({ "name": "no runs", "scopes": ["project:read"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let narrow = keyed["secret"].as_str().unwrap().to_string();

    let admin = signed_in_person(&addr, &key, "Rosa").await;
    let mut phone = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let val = person_with_passkey(&addr, &admin, "Val", &mut phone).await;
    let role = http()
        .put(format!("{addr}/v1/people/{val}/role"))
        .bearer_auth(&admin)
        .json(&json!({ "role": "viewer" }))
        .send()
        .await
        .unwrap();
    assert_eq!(role.status(), StatusCode::OK);
    let viewer = sign_in(&addr, &val, &mut phone).await;

    for path in [
        format!("/v1/runs/{run}/canvases"),
        format!("/v1/runs/{run}/canvases/1"),
    ] {
        for (who, token, status) in [
            ("the project's key", &key, StatusCode::OK),
            ("an admin's session", &admin, StatusCode::OK),
            ("a key without runs:read", &narrow, StatusCode::FORBIDDEN),
            ("a viewer's session", &viewer, StatusCode::FORBIDDEN),
        ] {
            let got = http()
                .get(format!("{addr}{path}"))
                .bearer_auth(token)
                .send()
                .await
                .unwrap();
            assert_eq!(got.status(), status, "{who}: {path}");
        }
    }
    let nobody = http()
        .get(format!("{addr}/v1/runs/{run}/canvases"))
        .send()
        .await
        .unwrap();
    assert_eq!(nobody.status(), StatusCode::UNAUTHORIZED);
    let unknown = http()
        .get(format!(
            "{addr}/v1/runs/0196f6a2-0000-7000-8000-000000000001/canvases"
        ))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(unknown.status(), StatusCode::NOT_FOUND);
}

// RFC 0074 step 4: a person's choice on a canvas, and the agent's wake.

/// Answers a question on a run's canvas: the status and the body.
async fn put_choice(
    addr: &str,
    token: &str,
    run: &str,
    n: u32,
    block: &str,
    body: &Value,
) -> (StatusCode, Value) {
    let r = http()
        .put(format!("{addr}/v1/runs/{run}/canvases/{n}/answers/{block}"))
        .bearer_auth(token)
        .json(body)
        .send()
        .await
        .unwrap();
    (r.status(), r.json().await.unwrap())
}

/// The tasks of the runs that woke an agent with a choice, as the runs say.
async fn choice_wakes(addr: &str, key: &str) -> Vec<String> {
    let runs = get_json(addr, key, "/v1/runs?limit=200").await;
    let mut tasks: Vec<String> = runs["runs"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|r| r["task"].as_str())
        .filter(|t| t.starts_with("You asked:"))
        .map(String::from)
        .collect();
    tasks.sort();
    tasks
}

/// The wakes once there are `count` of them, waiting up to ten seconds.
async fn wait_choice_wakes(addr: &str, key: &str, count: usize) -> Vec<String> {
    for _ in 0..200 {
        let tasks = choice_wakes(addr, key).await;
        if tasks.len() >= count {
            return tasks;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    choice_wakes(addr, key).await
}

/// A canvas that is one `Confirm`, whose block is `root`.
fn one_confirm() -> Value {
    json!({ "blocks": [{ "component": "Confirm", "question": "Ship it?", "recommended": "stop" }] })
}

/// RFC 0074 section 8, a run that has ended: a choice is kept, audited
/// without its words, and wakes the agent once with the question and the
/// option's title; the same answer again wakes no one, a different one is
/// refused with the first; a decline with a note is told in its own words;
/// a note is cut at 1,000 characters; a run that failed is woken too. The
/// events carry each answer under a key of its own, in order.
#[tokio::test]
async fn a_choice_wakes_the_agent_once_with_the_exact_message() {
    let fake = common::Fake::start().await;
    let (addr, key, db_url) = start_on_db().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let run = ask_run(&addr, &key, &agent, "linger over the plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;
    for _ in 0..2 {
        let shown = gateway.show(&one_question()).await;
        assert_ne!(shown["isError"], true, "{shown}");
    }
    wait_run(&addr, &key, &run, |r| r["status"] == "ended").await;

    // An option, with a note, long past the most a note may be.
    let long = "x".repeat(1_500);
    let (status, said) = put_choice(
        &addr,
        &key,
        &run,
        1,
        "decision_1",
        &json!({ "choice": "lite", "note": format!("  Fast enough. {long}  ") }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(
        (&said["status"], &said["woken"]),
        (&json!("answered"), &json!(true))
    );
    assert!(said.get("already").is_none(), "{said}");
    let kept_note = said["answer"]["note"].as_str().unwrap();
    assert_eq!(kept_note.chars().count(), 1_000, "cut at 1,000 characters");
    assert!(kept_note.starts_with("Fast enough. xxx"), "trimmed");
    let wakes = wait_choice_wakes(&addr, &key, 1).await;
    assert_eq!(
        wakes[0],
        format!(
            "You asked: Which database should we use? The person chose: SQLite [lite] \
             (you recommended Postgres). Their note: {}",
            Value::String(kept_note.to_string())
        )
    );

    // The same answer again is the first, and wakes no one. A different one
    // is refused and shows the first.
    let same = json!({ "choice": "lite", "note": kept_note });
    let (status, again) = put_choice(&addr, &key, &run, 1, "decision_1", &same).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["already"], true, "{again}");
    assert_eq!(again["answer"]["choice"], "lite");
    let (status, other) = put_choice(
        &addr,
        &key,
        &run,
        1,
        "decision_1",
        &json!({ "choice": "pg" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{other}");
    assert_eq!(other["error"]["code"], "already_answered");
    assert_eq!(other["error"]["answer"]["choice"], "lite");
    // The key the request carries answers a retry with the first answer.
    let keyed = |token: &str| {
        http()
            .put(format!(
                "{addr}/v1/runs/{run}/canvases/2/answers/decision_1"
            ))
            .bearer_auth(token)
            .header("Idempotency-Key", "decline-1")
            .json(&json!({ "choice": null, "declined": true, "note": "Neither: files." }))
            .send()
    };

    // A run that failed after it asked is woken by the answer as well.
    let db = connect(&db_url).await;
    db.execute(
        "UPDATE agent_runtime.runs SET outcome = 'failed' WHERE id::text = $1",
        &[&run],
    )
    .await
    .unwrap();
    let first = keyed(&key).await.unwrap();
    assert_eq!(first.status(), StatusCode::OK);
    let first: Value = first.json().await.unwrap();
    assert_eq!(first["woken"], true, "{first}");
    let retried: Value = keyed(&key).await.unwrap().json().await.unwrap();
    assert_eq!(
        retried, first,
        "a retry with the key is answered as the first"
    );
    let wakes = wait_choice_wakes(&addr, &key, 2).await;
    assert_eq!(wakes.len(), 2, "{wakes:?}");
    assert!(
        wakes.contains(
            &"You asked: Which database should we use? The person chose none of your \
              options. Their note: \"Neither: files.\""
                .to_string()
        ),
        "{wakes:?}"
    );
    // The same answer, a third way, and still two wakes.
    let (status, again) = put_choice(
        &addr,
        &key,
        &run,
        2,
        "decision_1",
        &json!({ "choice": null, "declined": true, "note": "Neither: files." }),
    )
    .await;
    assert_eq!((status, &again["already"]), (StatusCode::OK, &json!(true)));
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(choice_wakes(&addr, &key).await.len(), 2);

    // The answers are read back, and the events have them in order.
    let canvases = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases")).await;
    assert_eq!(
        canvases["canvases"][0]["answers"]["decision_1"]["choice"],
        "lite"
    );
    assert_eq!(
        canvases["canvases"][1]["answers"]["decision_1"],
        json!({ "choice": null, "declined": true, "note": "Neither: files." })
    );
    let (id1, id2) = (
        canvases["canvases"][0]["id"].as_str().unwrap(),
        canvases["canvases"][1]["id"].as_str().unwrap(),
    );
    let events = get_json(&addr, &key, &format!("/v1/runs/{run}/ag-ui")).await;
    let canvas_events: Vec<&Value> = events["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["key"].as_str().unwrap().starts_with("canvas."))
        .collect();
    let keys: Vec<&str> = canvas_events
        .iter()
        .map(|e| e["key"].as_str().unwrap())
        .collect();
    assert_eq!(
        keys,
        [
            format!("canvas.{id1}"),
            format!("canvas.{id1}.answered.decision_1"),
            format!("canvas.{id2}"),
            format!("canvas.{id2}.answered.decision_1"),
        ]
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
    );
    let event = &canvas_events[1]["event"];
    assert_eq!(
        (&event["type"], &event["name"]),
        (&json!("CUSTOM"), &json!("canvas_answer"))
    );
    assert_eq!(event["value"]["block"], "decision_1");
    assert_eq!(event["value"]["n"], 1);
    assert_eq!(event["value"]["answer"]["choice"], "lite");

    // The chain says an answer was given, whether it declined and how long
    // the note was, and none of the words.
    let audit = get_json(&addr, &key, "/v1/audit?limit=100").await;
    let given: Vec<&Value> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "canvas.answered")
        .collect();
    assert_eq!(given.len(), 2, "{audit}");
    // Newest first.
    assert_eq!(given[0]["data"]["declined"], true);
    assert_eq!(given[0]["data"]["note_chars"], 15);
    assert_eq!(given[1]["data"]["declined"], false);
    assert_eq!(given[1]["data"]["note_chars"], 1_000);
    assert_eq!(given[1]["data"]["block"], "decision_1");
    assert_eq!(given[1]["data"]["run_id"], run.as_str());
    assert_eq!(given[1]["actor"]["kind"], "key");
    assert!(
        !audit.to_string().contains("Neither"),
        "no words in the chain"
    );
    assert!(
        !audit.to_string().contains("Fast enough"),
        "no words in the chain"
    );
}

/// RFC 0074 section 8, a run still going: the answer is kept at once and
/// the agent is woken when the run ends, once.
#[tokio::test]
async fn a_choice_made_while_the_run_goes_wakes_it_when_it_ends() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let run = ask_run(&addr, &key, &agent, "linger over the plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;
    gateway.show(&one_confirm()).await;

    let (status, said) = put_choice(
        &addr,
        &key,
        &run,
        1,
        "root",
        &json!({ "choice": "proceed", "note": "Yes, today." }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(said["woken"], false, "{said}");
    let now = get_json(&addr, &key, &format!("/v1/runs/{run}")).await;
    assert_ne!(now["status"], "ended", "answered while it went");
    assert!(choice_wakes(&addr, &key).await.is_empty());
    // Asked again, it is the same answer and wakes nobody.
    let (_, again) = put_choice(
        &addr,
        &key,
        &run,
        1,
        "root",
        &json!({ "choice": "proceed", "note": "Yes, today." }),
    )
    .await;
    assert_eq!(again["already"], true);

    wait_run(&addr, &key, &run, |r| r["status"] == "ended").await;
    let wakes = wait_choice_wakes(&addr, &key, 1).await;
    assert_eq!(
        wakes,
        [
            r#"You asked: Ship it? The person chose: Go ahead [proceed] (you recommended Stop). Their note: "Yes, today.""#
        ]
    );
    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
    assert_eq!(
        choice_wakes(&addr, &key).await.len(),
        1,
        "one answer, one wake"
    );
}

/// RFC 0074 section 8: two different answers made at once are one answer
/// and one refusal; a run stopped by a person is not woken by an answer
/// made before, and its canvas takes no answer after.
#[tokio::test]
async fn two_answers_at_once_are_one_and_a_stopped_run_is_closed() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let run = ask_run(&addr, &key, &agent, "hang on a plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;
    gateway.show(&one_question()).await;
    gateway.show(&one_question()).await;

    let (for_pg, for_lite) = (json!({ "choice": "pg" }), json!({ "choice": "lite" }));
    let (a, b) = tokio::join!(
        put_choice(&addr, &key, &run, 1, "decision_1", &for_pg),
        put_choice(&addr, &key, &run, 1, "decision_1", &for_lite),
    );
    let mut statuses = [a.0, b.0];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{a:?} {b:?}"
    );
    let (won, lost) = if a.0 == StatusCode::OK {
        (&a, &b)
    } else {
        (&b, &a)
    };
    assert_eq!(lost.1["error"]["code"], "already_answered");
    assert_eq!(lost.1["error"]["answer"], won.1["answer"]);
    let kept = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases/1")).await;
    assert_eq!(kept["answers"]["decision_1"], won.1["answer"]);

    // A person stops the run: the answer already made wakes no one, the
    // same answer is still the first, and the second canvas is closed.
    let stopped = http()
        .post(format!("{addr}/v1/runs/{run}/stop"))
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(stopped.status(), StatusCode::OK);
    let (status, closed) = put_choice(
        &addr,
        &key,
        &run,
        2,
        "decision_1",
        &json!({ "choice": "pg" }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{closed}");
    assert_eq!(closed["error"]["code"], "stopped");
    let (status, same) = put_choice(&addr, &key, &run, 1, "decision_1", &won.1["answer"]).await;
    assert_eq!((status, &same["already"]), (StatusCode::OK, &json!(true)));
    let none = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases/2")).await;
    assert_eq!(none["answers"], json!({}), "the closed canvas kept nothing");
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    assert!(
        choice_wakes(&addr, &key).await.is_empty(),
        "a stopped run is not woken"
    );
}

/// RFC 0074 section 9: `runs:answer` is its own scope. A key with it alone
/// answers and reads nothing else; a key without it is refused.
#[tokio::test]
async fn the_scope_runs_answer_answers_and_nothing_else() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let run = ask_run(&addr, &key, &agent, "hang on a plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;
    gateway.show(&one_question()).await;
    gateway.show(&one_question()).await;

    let (answers_only, _) = key_with(&addr, &key, "page backend", &["runs:answer"]).await;
    let (everything_else, _) = key_with(
        &addr,
        &key,
        "reader",
        &["runs:read", "runs:start", "runs:stop"],
    )
    .await;
    let choice = json!({ "choice": "pg" });
    let (status, refused) =
        put_choice(&addr, &everything_else, &run, 1, "decision_1", &choice).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap()
            .contains("runs:answer")
    );
    let nobody = http()
        .put(format!(
            "{addr}/v1/runs/{run}/canvases/1/answers/decision_1"
        ))
        .json(&choice)
        .send()
        .await
        .unwrap();
    assert_eq!(nobody.status(), StatusCode::UNAUTHORIZED);

    let (status, said) = put_choice(&addr, &answers_only, &run, 1, "decision_1", &choice).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    // It answers, and it cannot read the run, its canvases or its events.
    for path in [
        format!("/v1/runs/{run}"),
        format!("/v1/runs/{run}/canvases"),
        format!("/v1/runs/{run}/canvases/1"),
        format!("/v1/runs/{run}/ag-ui"),
    ] {
        let read = http()
            .get(format!("{addr}{path}"))
            .bearer_auth(&answers_only)
            .send()
            .await
            .unwrap();
        assert_eq!(read.status(), StatusCode::FORBIDDEN, "{path}");
    }
    // The audit chain names the key that answered.
    let audit = get_json(&addr, &key, "/v1/audit?limit=100").await;
    assert!(
        audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["action"] == "canvas.answered" && e["actor"]["kind"] == "key"),
        "{audit}"
    );
    // A run of another project is not found, nor a canvas that is not there.
    let (status, _) = put_choice(&addr, &answers_only, &run, 9, "decision_1", &choice).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = put_choice(
        &addr,
        &answers_only,
        "0196f6a2-0000-7000-8000-000000000001",
        1,
        "decision_1",
        &choice,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

/// RFC 0074 section 8: a choice the canvas did not offer is refused with
/// the code of agent-canvas's check, and nothing is kept or woken.
#[tokio::test]
async fn a_choice_the_canvas_did_not_offer_is_refused_with_its_code() {
    let fake = common::Fake::start().await;
    let (addr, key) = start().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let run = ask_run(&addr, &key, &agent, "linger over the plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;
    gateway.show(&one_question()).await;
    gateway.show(&one_confirm()).await;
    wait_run(&addr, &key, &run, |r| r["status"] == "ended").await;

    // The block of the Text on the first canvas, which is no question.
    let first = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases/1")).await;
    let text_block = first["messages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|m| {
            m["updateComponents"]["components"]
                .as_array()
                .into_iter()
                .flatten()
        })
        .find(|c| c["component"] == "Text")
        .and_then(|c| c["id"].as_str())
        .unwrap()
        .to_string();

    let cases = [
        (
            1,
            "decision_1",
            json!({ "choice": "mysql" }),
            422,
            "unknown_option",
        ),
        (
            1,
            "decision_1",
            json!({ "choice": "pg", "extra": 1 }),
            400,
            "bad_action",
        ),
        (
            1,
            "decision_1",
            json!({ "choice": null }),
            400,
            "bad_action",
        ),
        (1, "decision_1", json!("pg"), 400, "bad_action"),
        (
            1,
            "decision_9",
            json!({ "choice": "pg" }),
            422,
            "unknown_block",
        ),
        (
            1,
            text_block.as_str(),
            json!({ "choice": "pg" }),
            422,
            "wrong_block_kind",
        ),
        (
            2,
            "root",
            json!({ "choice": null, "declined": true }),
            422,
            "decline_not_offered",
        ),
        (2, "root", json!({ "choice": "pg" }), 422, "unknown_option"),
    ];
    for (n, block, body, want, code) in cases {
        let (status, refused) = put_choice(&addr, &key, &run, n, block, &body).await;
        assert_eq!(status.as_u16(), want, "{block} {body}: {refused}");
        assert_eq!(refused["error"]["code"], code, "{block} {body}: {refused}");
    }
    // A body too large is refused as it is.
    let (status, big) = put_choice(
        &addr,
        &key,
        &run,
        1,
        "decision_1",
        &json!({ "choice": "pg", "note": "y".repeat(5_000) }),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{big}");

    let all = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases")).await;
    assert!(
        all["canvases"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["answers"] == json!({})),
        "nothing was kept: {all}"
    );
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert!(choice_wakes(&addr, &key).await.is_empty());
}

/// RFC 0074 section 8: a repeat of an answer is the first answer again and
/// makes no second wake, but a wake that was lost is made again, once, with
/// the same message: the wake's key names one event, so the repeat is
/// harmless when the first wake happened and a retry when it did not.
#[tokio::test]
async fn a_repeated_answer_makes_a_lost_wake_again_and_never_a_second() {
    let fake = common::Fake::start().await;
    let (addr, key, db_url) = start_on_db().await;
    let agent = canvas_agent(&addr, &key, &fake).await;
    let run = ask_run(&addr, &key, &agent, "linger over the plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;
    gateway.show(&one_question()).await;
    wait_run(&addr, &key, &run, |r| r["status"] == "ended").await;
    let canvas = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases/1")).await;
    let wake_key = format!(
        "canvas:{}:decision_1:answered",
        canvas["id"].as_str().unwrap()
    );
    let db = connect(&db_url).await;
    let wakes = || async {
        db.query(
            "SELECT reason FROM agent_shift.wakes WHERE dedup_key = $1",
            &[&wake_key],
        )
        .await
        .unwrap()
        .iter()
        .map(|r| r.get::<_, Value>(0))
        .collect::<Vec<Value>>()
    };
    let message = "You asked: Which database should we use? The person chose: Postgres [pg] \
                   (your recommendation).";
    let choice = json!({ "choice": "pg" });

    let (status, first) = put_choice(&addr, &key, &run, 1, "decision_1", &choice).await;
    assert_eq!(
        (status, &first["woken"]),
        (StatusCode::OK, &json!(true)),
        "{first}"
    );
    assert_eq!(wakes().await.len(), 1);

    // A plain repeat: the wake is there, so nothing more is made.
    let (_, repeat) = put_choice(&addr, &key, &run, 1, "decision_1", &choice).await;
    assert_eq!(
        (&repeat["already"], &repeat["woken"]),
        (&json!(true), &json!(true))
    );
    assert_eq!(wakes().await.len(), 1, "one answer, one wake");

    // The wake is lost, as when it failed: a repeat makes it again, once.
    db.execute(
        "DELETE FROM agent_shift.wakes WHERE dedup_key = $1",
        &[&wake_key],
    )
    .await
    .unwrap();
    assert!(wakes().await.is_empty());
    let (_, retried) = put_choice(&addr, &key, &run, 1, "decision_1", &choice).await;
    assert_eq!(
        (&retried["already"], &retried["woken"]),
        (&json!(true), &json!(true))
    );
    let made = wakes().await;
    assert_eq!(made.len(), 1, "{made:?}");
    assert_eq!(made[0]["task"], message);
    let (_, last) = put_choice(&addr, &key, &run, 1, "decision_1", &choice).await;
    assert_eq!(last["woken"], true);
    assert_eq!(wakes().await.len(), 1, "and no more after that");
}

/// A viewer's session: made, given the viewer role and signed in.
async fn viewer_session(addr: &str, key: &str) -> String {
    use webauthn_authenticator_rs::WebauthnAuthenticator;
    use webauthn_authenticator_rs::softpasskey::SoftPasskey;
    let admin = signed_in_person(addr, key, "Rosa").await;
    let mut phone = WebauthnAuthenticator::new(SoftPasskey::new(true));
    let val = person_with_passkey(addr, &admin, "Val", &mut phone).await;
    let role = http()
        .put(format!("{addr}/v1/people/{val}/role"))
        .bearer_auth(&admin)
        .json(&json!({ "role": "viewer" }))
        .send()
        .await
        .unwrap();
    assert_eq!(role.status(), StatusCode::OK);
    sign_in(addr, &val, &mut phone).await
}

/// RFC 0074 section 15: the project's questions across runs, newest first,
/// each with its answer, who gave it and when, and what it came to; the
/// three figures for the period; every filter; paging by a cursor; and a
/// viewer's session, which does not read runs' words, is refused.
#[tokio::test]
async fn questions_are_listed_across_runs_with_filters_and_pages() {
    let fake = common::Fake::start().await;
    let (addr, key, db_url) = start_on_db().await;
    let agent = canvas_agent(&addr, &key, &fake).await;

    // Run one asks a decision and a confirm; run two asks a decision, twice.
    let one = ask_run(&addr, &key, &agent, "hang on the first plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &one).await;
    gateway.show(&one_question()).await;
    gateway.show(&one_confirm()).await;
    let two = ask_run(&addr, &key, &agent, "hang on the second plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &two).await;
    gateway.show(&one_question()).await;
    gateway.show(&one_question()).await;

    // Taken the recommendation, took another option, declined with a note,
    // and one left open.
    let answers = [
        (&one, 1, "decision_1", json!({ "choice": "pg" })),
        (&one, 2, "root", json!({ "choice": "proceed" })),
        (
            &two,
            1,
            "decision_1",
            json!({ "choice": null, "declined": true, "note": "None of these." }),
        ),
    ];
    for (run, n, block, body) in &answers {
        let (status, said) = put_choice(&addr, &key, run, *n, block, body).await;
        assert_eq!(status, StatusCode::OK, "{said}");
    }

    // The first run's questions were asked three days ago.
    connect(&db_url)
        .await
        .execute(
            "UPDATE agent_runtime.canvas_questions SET created_at = now() - interval '3 days'
             WHERE canvas_id IN (SELECT id FROM agent_runtime.canvases WHERE run_id::text = $1)",
            &[&one],
        )
        .await
        .unwrap();

    let all = get_json(&addr, &key, "/v1/questions").await;
    let list = all["questions"].as_array().unwrap();
    assert_eq!(list.len(), 4, "{all}");
    assert_eq!(
        all["summary"],
        json!({ "asked": 4, "answered": 3, "recommended": 1, "declined": 1 }),
        "{all}"
    );
    assert!(all["cursor"].is_null(), "{all}");
    // Newest first: run two's, then run one's.
    let order: Vec<(&str, i64)> = list
        .iter()
        .map(|q| (q["run_id"].as_str().unwrap(), q["n"].as_i64().unwrap()))
        .collect();
    assert_eq!(order[..2], [(two.as_str(), 2), (two.as_str(), 1)], "{all}");
    assert_eq!(order[2].0, one, "{all}");

    let first_of_two = &list[1];
    assert_eq!(first_of_two["agent_id"], agent.as_str());
    assert_eq!(first_of_two["question"], "Which database should we use?");
    assert_eq!(first_of_two["recommended"], "pg");
    assert_eq!(first_of_two["kind"], "decide");
    assert_eq!(
        first_of_two["options"][1],
        json!({ "id": "lite", "title": "SQLite" })
    );
    assert_eq!(first_of_two["outcome"], "declined");
    let answer = &first_of_two["answer"];
    assert_eq!(answer["declined"], true);
    assert_eq!(answer["note"], "None of these.");
    assert!(
        answer["answered_by"].as_str().unwrap().starts_with("key:"),
        "{answer}"
    );
    assert!(answer["answered_at"].is_string(), "{answer}");
    // An open question has no answer and no outcome.
    assert!(
        list[0]["answer"].is_null() && list[0]["outcome"].is_null(),
        "{all}"
    );

    // Each filter.
    let count = |q: Value| q["questions"].as_array().unwrap().len();
    for (query, wanted) in [
        ("state=open", 1),
        ("state=answered", 3),
        ("outcome=recommended", 1),
        ("outcome=other", 1),
        ("outcome=declined", 1),
        ("state=open&outcome=declined", 0),
        (&format!("agent={agent}"), 4),
        ("agent=0196f6a2-0000-7000-8000-000000000001", 0),
        ("since=2999-01-01T00:00:00Z", 0),
        ("until=2000-01-01T00:00:00Z", 0),
    ] {
        let got = get_json(&addr, &key, &format!("/v1/questions?{query}")).await;
        assert_eq!(count(got.clone()), wanted, "{query}: {got}");
    }
    // The period: two were asked now, two three days ago. The figures are
    // those of the period, whatever the state asked for.
    let day_ago = (chrono::Utc::now() - chrono::Duration::days(1))
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let recent = get_json(&addr, &key, &format!("/v1/questions?since={day_ago}")).await;
    assert_eq!(count(recent.clone()), 2, "{recent}");
    assert_eq!(
        recent["summary"],
        json!({ "asked": 2, "answered": 1, "recommended": 0, "declined": 1 }),
        "{recent}"
    );
    let older = get_json(
        &addr,
        &key,
        &format!("/v1/questions?until={day_ago}&state=open"),
    )
    .await;
    assert_eq!(count(older.clone()), 0, "{older}");
    assert_eq!(older["summary"]["asked"], 2, "{older}");

    // Pages of two, each starting where the last stopped.
    let page_one = get_json(&addr, &key, "/v1/questions?limit=2").await;
    assert_eq!(count(page_one.clone()), 2, "{page_one}");
    let cursor = page_one["cursor"].as_str().unwrap().to_string();
    let page_two: Value = http()
        .get(format!("{addr}/v1/questions"))
        .query(&[("limit", "2"), ("cursor", cursor.as_str())])
        .bearer_auth(&key)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(count(page_two.clone()), 2, "{page_two}");
    assert!(page_two["cursor"].is_null(), "{page_two}");
    let paged: Vec<Value> = page_one["questions"]
        .as_array()
        .unwrap()
        .iter()
        .chain(page_two["questions"].as_array().unwrap())
        .cloned()
        .collect();
    assert_eq!(&paged, list, "pages put together are the whole list");

    // What cannot be read.
    for query in [
        "state=maybe",
        "outcome=best",
        "since=yesterday",
        "cursor=nonsense",
    ] {
        let r = http()
            .get(format!("{addr}/v1/questions?{query}"))
            .bearer_auth(&key)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST, "{query}");
    }
    let keyed: Value = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .json(&json!({ "name": "no runs", "scopes": ["project:read"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let viewer = viewer_session(&addr, &key).await;
    for (who, token, status) in [
        (
            "a key without runs:read",
            keyed["secret"].as_str().unwrap(),
            StatusCode::FORBIDDEN,
        ),
        ("a viewer's session", viewer.as_str(), StatusCode::FORBIDDEN),
    ] {
        let r = http()
            .get(format!("{addr}/v1/questions"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), status, "{who}");
    }
    let nobody = http()
        .get(format!("{addr}/v1/questions"))
        .send()
        .await
        .unwrap();
    assert_eq!(nobody.status(), StatusCode::UNAUTHORIZED);
}

/// RFC 0074 section 16: `canvas_days` is checked, kept in the project's
/// settings and read back, and its change needs an admin's scope. The daily
/// prune deletes only the canvases older than it, with their questions and
/// answers, and says so in the audit chain with counts and no words. A
/// deleted canvas is gone (410) to a read and to an answer, never found
/// again as new, and its number is not taken by the run's next canvas.
#[tokio::test]
async fn old_canvases_are_pruned_and_are_gone_after() {
    let fake = common::Fake::start().await;
    let (addr, key, db_url) = start_on_db().await;
    let agent = canvas_agent(&addr, &key, &fake).await;

    // The setting: a number from 1 to ten years, or none.
    let put = |body: Value, token: String| {
        let addr = addr.clone();
        async move {
            let r = http()
                .put(format!("{addr}/v1/canvases/settings"))
                .bearer_auth(token)
                .json(&body)
                .send()
                .await
                .unwrap();
            (r.status(), r.json::<Value>().await.unwrap())
        }
    };
    assert_eq!(
        get_json(&addr, &key, "/v1/canvases/settings").await,
        json!({ "canvas_days": null })
    );
    for bad in [
        json!({ "canvas_days": 0 }),
        json!({ "canvas_days": 3651 }),
        json!({ "canvas_days": 30, "more": 1 }),
    ] {
        let (status, said) = put(bad.clone(), key.clone()).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}: {said}");
    }
    let runs_only: Value = http()
        .post(format!("{addr}/v1/keys"))
        .bearer_auth(&key)
        .json(&json!({ "name": "reads", "scopes": ["runs:read", "runs:answer"] }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let reads = runs_only["secret"].as_str().unwrap().to_string();
    let (status, _) = put(json!({ "canvas_days": 30 }), reads.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        get_json(&addr, &reads, "/v1/canvases/settings").await["canvas_days"],
        json!(null),
        "reading needs runs:read only"
    );

    // A run with a question, answered, and a note, both shown at once.
    let run = ask_run(&addr, &key, &agent, "hang on the old plan").await;
    let gateway = Gateway::of(&addr, &key, &fake, &run).await;
    gateway.show(&one_question()).await;
    gateway.show(&one_text("A second canvas.")).await;
    let (status, said) = put_choice(
        &addr,
        &key,
        &run,
        1,
        "decision_1",
        &json!({ "choice": "pg" }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{said}");

    let owner = connect(&db_url).await;
    let backdate = |n: i32, days: i32| {
        let (owner, run) = (&owner, run.clone());
        async move {
            owner
                .execute(
                    "UPDATE agent_runtime.canvases SET created_at = now() - make_interval(days => $2)
                     WHERE run_id::text = $1 AND n = $3",
                    &[&run, &days, &n],
                )
                .await
                .unwrap();
        }
    };
    backdate(1, 40).await;

    let app = runtime::canvases::prune;
    let pool = pool(&as_app(&db_url).await).unwrap();
    // Nothing is set: nothing is deleted, however old.
    assert_eq!(app(&pool).await.unwrap(), 0);
    let (status, said) = put(json!({ "canvas_days": 30 }), key.clone()).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    assert_eq!(said["canvas_days"], 30);
    // The setting is a section of the project's settings document.
    let document = get_json(&addr, &key, "/v1/settings").await;
    assert_eq!(
        document["sections"]["canvas"]["canvas_days"], 30,
        "{document}"
    );

    // Run as the server's own role, which may delete only what it is given
    // the right to. Only the 40-day-old canvas is older than 30 days.
    assert_eq!(app(&pool).await.unwrap(), 1);
    assert_eq!(app(&pool).await.unwrap(), 0, "a second pass finds nothing");
    let rows = |table: &'static str| {
        let owner = &owner;
        async move {
            owner
                .query_one(&format!("SELECT count(*) FROM agent_runtime.{table}"), &[])
                .await
                .unwrap()
                .get::<_, i64>(0)
        }
    };
    assert_eq!(rows("canvases").await, 1);
    assert_eq!(rows("canvas_answers").await, 0, "its answer went with it");
    assert_eq!(rows("canvas_questions").await, 0, "and its question");

    // The kept canvas is read as before; the deleted one is gone.
    let kept = get_json(&addr, &key, &format!("/v1/runs/{run}/canvases")).await;
    let numbers: Vec<i64> = kept["canvases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["n"].as_i64().unwrap())
        .collect();
    assert_eq!(numbers, [2], "{kept}");
    let read = |n: i32| {
        http()
            .get(format!("{addr}/v1/runs/{run}/canvases/{n}"))
            .bearer_auth(&key)
            .send()
    };
    assert_eq!(read(2).await.unwrap().status(), StatusCode::OK);
    let gone = read(1).await.unwrap();
    assert_eq!(gone.status(), StatusCode::GONE);
    assert_eq!(gone.json::<Value>().await.unwrap()["error"]["code"], "gone");
    assert_eq!(
        read(9).await.unwrap().status(),
        StatusCode::NOT_FOUND,
        "a canvas that never was is not found"
    );
    // An answer to it is refused the same way, a repeat of it too.
    for _ in 0..2 {
        let (status, said) = put_choice(
            &addr,
            &key,
            &run,
            1,
            "decision_1",
            &json!({ "choice": "pg" }),
        )
        .await;
        assert_eq!(status, StatusCode::GONE, "{said}");
        assert_eq!(said["error"]["code"], "gone", "{said}");
    }

    // The chain has what was deleted, as counts.
    let audit = get_json(&addr, &key, "/v1/audit?limit=100").await;
    let pruned: Vec<&Value> = audit["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["action"] == "canvas.pruned")
        .collect();
    assert_eq!(pruned.len(), 1, "{audit}");
    assert_eq!(
        pruned[0]["data"],
        json!({ "canvases": 1, "answers": 1, "questions": 1, "canvas_days": 30 })
    );
    assert_eq!(pruned[0]["actor"]["id"], "canvas-prune");
    assert!(!pruned[0].to_string().contains("database"), "no words");
    assert!(
        audit["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["action"] == "canvas_settings.set"),
        "the change of the setting is in the chain"
    );

    // Every canvas of the run deleted: its next one still takes a new number.
    backdate(2, 40).await;
    assert_eq!(app(&pool).await.unwrap(), 1);
    assert_eq!(rows("canvases").await, 0);
    let next = gateway.show(&one_text("A third canvas.")).await;
    assert_eq!(next["structuredContent"]["canvas"], 3, "{next}");
    assert_eq!(read(2).await.unwrap().status(), StatusCode::GONE);
    assert_eq!(read(3).await.unwrap().status(), StatusCode::OK);

    // Turned off, nothing more is deleted.
    let (status, said) = put(json!({ "canvas_days": null }), key.clone()).await;
    assert_eq!(status, StatusCode::OK, "{said}");
    backdate(3, 4000).await;
    assert_eq!(app(&pool).await.unwrap(), 0);
}

/// Every row of the server's tables that holds `word`, in any case, as
/// `schema.table: row`. For a test that something is nowhere any more.
async fn rows_with(db: &str, word: &str) -> Vec<String> {
    let c = connect(db).await;
    let tables = c
        .query(
            "SELECT format('%I.%I', schemaname, tablename) FROM pg_tables
             WHERE schemaname NOT IN ('pg_catalog', 'information_schema') ORDER BY 1",
            &[],
        )
        .await
        .unwrap();
    assert!(tables.len() > 60, "every product's tables");
    let mut found = Vec::new();
    for t in tables {
        let table: String = t.get(0);
        let rows = c
            .query(
                &format!(
                    "SELECT t::text FROM {table} t WHERE t::text ILIKE '%' || $1::text || '%'"
                ),
                &[&word],
            )
            .await
            .unwrap();
        found.extend(
            rows.iter()
                .map(|r| format!("{table}: {}", r.get::<_, String>(0))),
        );
    }
    found
}

/// RFC 0076: a retired agent is deleted for good by an admin who names it.
/// One word, said in everything an agent keeps, is afterwards in no table
/// but the audit chain and in no file of its own; the money it spent still
/// counts.
#[tokio::test]
async fn a_retired_agent_is_deleted_with_all_it_was_told() {
    use reqwest::Method;
    const WORD: &str = "heliotrope";
    let fake = common::Fake::start().await;
    let st = start_with_broker("http://127.0.0.1:9/").await;
    let (addr, key) = (st.addr.as_str(), st.key.as_str());
    let session = signed_in_person(addr, key, "Rosa").await;
    let send = |method: Method, path: &str, auth: &str, body: Option<Value>| {
        let mut r = http()
            .request(method, format!("{addr}{path}"))
            .bearer_auth(auth);
        if let Some(b) = body {
            r = r.json(&b);
        }
        async move {
            let r = r.send().await.unwrap();
            let status = r.status();
            (status, r.json::<Value>().await.unwrap_or(Value::Null))
        }
    };
    let db = connect(&st.url).await;

    // The project's files: one of the project's own, and the agent's.
    let folder = st.socket.parent().unwrap().join("user/Files");
    std::fs::create_dir_all(folder.join("company")).unwrap();
    std::fs::write(folder.join("company/plans.md"), "# Plans").unwrap();
    let folder = std::fs::canonicalize(&folder).unwrap();
    let project = project_id_of(addr, key).await;
    {
        let pool = pool(&st.url).unwrap();
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        let program = runtime::mcp::Program {
            command: vec!["fella-fs".into()],
            env: Vec::new(),
            read: Vec::new(),
            change: vec![folder.to_string_lossy().into()],
            network: false,
        };
        let owner = Actor::owner();
        runtime::mcp::add_program(&tx, &owner, &project, "kb", "Files", "documents", &program)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    }
    let place = Some(json!({ "place": "kb" }));
    let (status, _) = send(Method::PUT, "/v1/knowledge", &session, place).await;
    assert_eq!(status, StatusCode::OK);

    // An agent that is told the word in every way there is.
    let secret = send(Method::POST, "/v1/webhook-secret", key, None).await.1;
    let (app, _) = drafting_app(secret["secret"].as_str().unwrap().to_string()).await;
    for tool in [
        json!({ "name": "posts.draft", "kind": "webhook", "url": app }),
        json!({ "name": "posts.send", "kind": "webhook", "url": app, "needs_approval": true }),
        json!({ "name": "note_save", "kind": "library" }),
    ] {
        let (status, why) = send(Method::POST, "/v1/tools", key, Some(tool)).await;
        assert_eq!(status, StatusCode::CREATED, "{why}");
    }
    let agent = agent_on(addr, key, &fake, 5.0).await;
    revise_agent(addr, key, &agent, |s| {
        s["instructions"] = json!(format!("Speak of the {WORD}."));
        s["tools"] = json!(["posts.draft", "posts.send", "note_save"]);
        s["canvas"] = json!("on");
        s["warm"] = json!(5);
    })
    .await;
    let of = |rest: &str| format!("/v1/agents/{agent}/{rest}");
    let (status, why) = send(
        Method::POST,
        &of("memory"),
        key,
        Some(
            json!({ "kind": "lesson", "text": format!("The {WORD} is in flower."),
                     "trust": "trusted" }),
        ),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{why}");
    let (status, why) = send(
        Method::PUT,
        &of("core-notes"),
        &session,
        Some(json!({ "text": format!("Water the {WORD}.") })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    let upload = http()
        .post(format!("{addr}{}?name={WORD}.txt", of("uploads")))
        .bearer_auth(key)
        .header("content-type", "text/plain")
        .body("a file")
        .send()
        .await
        .unwrap();
    assert_eq!(upload.status(), StatusCode::CREATED);
    for (path, body) in [
        (
            "schedules/daily",
            json!({ "agent_id": agent, "cron": "0 9 * * *", "task": format!("The {WORD} report.") }),
        ),
        (
            "timers/later",
            json!({ "agent_id": agent, "at": "2099-01-01T00:00:00Z", "task": format!("Prune the {WORD}.") }),
        ),
    ] {
        let (status, why) = send(Method::PUT, &format!("/v1/{path}"), key, Some(body)).await;
        assert!(status.is_success(), "{path}: {status} {why}");
    }
    for (scope, id) in [
        ("project", ""),
        ("member", agent.as_str()),
        ("label", "story:42"),
    ] {
        let budget = json!({ "scope": scope, "scope_id": id, "period": "month", "limit_usd": 50 });
        let (status, why) = send(Method::PUT, "/v1/budgets", key, Some(budget)).await;
        assert!(status.is_success(), "{scope}: {why}");
    }

    // One run done, in a conversation, its sandbox kept warm; and one that
    // calls tools, shows a canvas and has a call waiting for a person.
    let task = format!("Describe the {WORD}.");
    let labels = ["story:42".to_string(), format!("thread:{WORD}")];
    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
    let done = ask_labelled(addr, key, &agent, &task, &labels).await;
    let done = wait_run(addr, key, &done, |r| r["status"] == "ended").await;
    assert_eq!(done["outcome"], "done", "{done}");
    wait_warm(addr, key, |l| l.len() == 1).await;
    let wake = json!({ "agent_id": agent, "task": format!("Smell the {WORD}.") });
    let (status, why) = send(Method::POST, "/v1/wakes", key, Some(wake)).await;
    assert_eq!(status, StatusCode::ACCEPTED, "{why}");
    for _ in 0..200 {
        let runs = get_json(addr, key, "/v1/runs?status=ended").await;
        if runs["runs"].as_array().unwrap().len() == 2 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    let going = ask_run(addr, key, &agent, &format!("Prune the {WORD}; hang on.")).await;
    let gateway = Gateway::of(addr, key, &fake, &going).await;
    let said = json!({ "text": format!("The {WORD} opens today.") });
    for tool in ["posts.draft", "posts.send"] {
        let answered = gateway.call(tool, &said).await;
        assert_ne!(answered["isError"], true, "{tool}: {answered}");
    }
    let note = json!({ "name": "plants", "text": format!("# Plants\n- a {WORD}\n") });
    let noted = gateway.call("note_save", &note).await;
    assert_ne!(noted["isError"], true, "{noted}");
    let shown = gateway.show(&one_text(WORD)).await;
    assert_ne!(shown["isError"], true, "{shown}");
    let (_, room) = send(
        Method::POST,
        "/v1/rooms",
        &session,
        Some(json!({ "title": "Garden", "agents": [agent] })),
    )
    .await;
    let own = folder.join("Agents/Ben");
    assert!(own.join("Memory/plants.md").is_file());
    let held = rows_with(&st.url, WORD).await;
    for table in [
        "runs",
        "tool_calls",
        "proposals",
        "canvases",
        "agent_revisions",
        "core_notes",
        "uploads",
        "timers",
        "schedules",
        "idempotency_keys",
        "records",
        "wakes",
        "warm_sandboxes",
    ] {
        assert!(
            held.iter().any(|r| r.contains(&format!(".{table}: "))),
            "the word was to be in {table}"
        );
    }

    // Refused while it is active, and while anything of it still goes.
    let delete = |who: &str, name: &str| {
        let r = http()
            .delete(format!("{addr}/v1/members/{agent}"))
            .query(&[("name", name)])
            .bearer_auth(who);
        async move {
            let r = r.send().await.unwrap();
            (r.status(), r.text().await.unwrap())
        }
    };
    let (status, why) = delete(&session, "Ben").await;
    assert_eq!(status, StatusCode::CONFLICT, "{why}");
    assert!(why.contains("retire it first"), "{why}");
    let retire = Some(json!({ "status": "retired" }));
    let (status, why) = send(
        Method::PUT,
        &format!("/v1/members/{agent}/status"),
        key,
        retire,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{why}");
    let (status, why) = delete(&session, "Ben").await;
    assert_eq!(status, StatusCode::CONFLICT, "{why}");
    assert!(why.contains("a moment ago"), "{why}");
    // A minute later.
    db.execute(
        "UPDATE agent_runtime.runs SET ended_at = ended_at - interval '2 minutes'",
        &[],
    )
    .await
    .unwrap();

    // Never by a key, nor under another name, nor from another project.
    let (status, why) = delete(key, "Ben").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{why}");
    let (status, why) = delete(&session, "ben").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{why}");
    let elsewhere = {
        let pool = pool(&st.url).unwrap();
        let mut conn = pool.get().await.unwrap();
        let tx = conn.transaction().await.unwrap();
        let p = keys::create_project(&tx, &Actor::owner(), "Elsewhere")
            .await
            .unwrap();
        let all: Vec<String> = SCOPES.iter().map(|s| s.to_string()).collect();
        let k = keys::create_key(&tx, &Actor::owner(), &p.id, "first", &all)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        k.secret
    };
    let stranger = signed_in_person(addr, &elsewhere, "Max").await;
    let (status, why) = delete(&stranger, "Ben").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{why}");
    assert!(own.is_dir(), "a refusal removes nothing");

    // Deleted, once its last shift has been put away.
    let spent = |budgets: &Value| -> Vec<(String, f64)> {
        let mut spent: Vec<(String, f64)> = budgets["budgets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|b| b["scope"] != "member")
            .map(|b| (b["scope"].to_string(), b["spent_usd"].as_f64().unwrap()))
            .collect();
        spent.sort_by(|a, b| a.0.cmp(&b.0));
        spent
    };
    let budgets = get_json(addr, key, "/v1/budgets").await;
    let insights = get_json(addr, key, "/v1/insights?days=7").await;
    assert!(spent(&budgets).iter().all(|(_, usd)| *usd > 0.0));
    let mut last = (StatusCode::CONFLICT, String::new());
    for _ in 0..100 {
        last = delete(&session, "Ben").await;
        if last.0 != StatusCode::CONFLICT {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert_eq!(last.0, StatusCode::NO_CONTENT, "{}", last.1);

    // The word is nowhere but in the audit chain, which only grows.
    let left: Vec<String> = rows_with(&st.url, WORD)
        .await
        .into_iter()
        .filter(|r| !r.contains("audit_events: "))
        .collect();
    assert!(left.is_empty(), "{left:#?}");
    assert!(!own.exists() && !folder.join(".versions/Agents/Ben").exists());
    assert!(folder.join("company/plans.md").is_file());
    let chain = get_json(addr, key, "/v1/audit/verify").await;
    assert_eq!(chain["ok"], true, "{chain}");
    let events = get_json(addr, key, "/v1/audit?action=member.deleted").await;
    assert_eq!(data_of(&events["events"][0])["name"], "Ben", "{events}");

    // Its money still counts, against the same budgets and days.
    let after = get_json(addr, key, "/v1/budgets").await;
    assert_eq!(spent(&after), spent(&budgets));
    assert_eq!(
        after["budgets"].as_array().unwrap().len(),
        2,
        "its own went"
    );
    let later = get_json(addr, key, "/v1/insights?days=7").await;
    for part in ["spend", "runs", "run_times"] {
        assert_eq!(later[part], insights[part], "{part}");
    }

    // It is in no list, and nothing finds it.
    for path in [
        "/v1/members",
        "/v1/runs",
        "/v1/approvals",
        "/v1/warm-sandboxes",
    ] {
        let listed = get_json(addr, key, path).await.to_string();
        assert!(!listed.contains(&agent), "{path}: {listed}");
    }
    let (_, seen) = send(
        Method::GET,
        &format!("/v1/rooms/{}", room["id"].as_str().unwrap()),
        &session,
        None,
    )
    .await;
    assert!(!seen["members"].to_string().contains(&agent), "{seen}");
    for (method, path, body) in [
        (Method::GET, format!("/v1/agents/{agent}"), None),
        (
            Method::PUT,
            format!("/v1/members/{agent}/status"),
            Some(json!({ "status": "active" })),
        ),
        (
            Method::PUT,
            format!("/v1/members/{agent}"),
            Some(json!({ "name": "Back" })),
        ),
        (
            Method::POST,
            "/v1/runs".to_string(),
            Some(json!({ "agent_id": agent, "task": "Anyone there?" })),
        ),
    ] {
        let (status, why) = send(method, &path, key, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}: {why}");
    }
    assert_eq!(delete(&session, "Ben").await.0, StatusCode::NOT_FOUND);

    // Its name is free, and the new Ben starts with nothing of the old.
    let ben = Some(json!({ "kind": "agent", "name": "Ben" }));
    let (status, ben) = send(Method::POST, "/v1/members", key, ben).await;
    assert_eq!(status, StatusCode::CREATED, "{ben}");
    assert_ne!(ben["id"], json!(agent));

    // A person is not deleted this way.
    let people = get_json(addr, key, "/v1/people").await;
    let rosa = json!({ "kind": "person", "person_id": people["people"][0]["id"] });
    let (_, rosa) = send(Method::POST, "/v1/members", key, Some(rosa)).await;
    let refused = http()
        .delete(format!(
            "{addr}/v1/members/{}",
            rosa["id"].as_str().unwrap()
        ))
        .query(&[("name", "Rosa")])
        .bearer_auth(&session)
        .send()
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
}
