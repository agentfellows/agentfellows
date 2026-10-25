//! A database of its own for each test, with `tests/schema.sql` installed.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use deadpool_postgres::{Config, Pool, Runtime};
use tokio_postgres::{Client, NoTls};

/// The server tests use: `docker compose up -d --wait` starts it.
pub fn server_url() -> String {
    std::env::var("AGENTFELLOWS_CONTROL_PLANE_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5439/postgres".into())
}

pub async fn connect(url: &str) -> Client {
    let (client, conn) = tokio_postgres::connect(url, NoTls)
        .await
        .expect("Postgres for tests: docker compose up -d --wait");
    tokio::spawn(conn);
    client
}

/// A pool of connections to `url`, as an application holds one.
// Each test file compiles this module on its own, and not all use it.
#[allow(dead_code)]
pub fn pool(url: &str) -> Pool {
    let cfg = Config {
        url: Some(url.to_string()),
        ..Config::default()
    };
    cfg.create_pool(Some(Runtime::Tokio1), NoTls).unwrap()
}

/// Counts the databases this test process made. The clock alone is not
/// enough: on macOS it moves in whole microseconds, so two tests starting
/// together read the same time.
static MADE: AtomicU64 = AtomicU64::new(0);

/// A fresh database with the audit table, and its URL.
#[allow(dead_code)]
pub async fn fresh_db() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = MADE.fetch_add(1, Ordering::Relaxed);
    let name = format!("control_plane_test_{}_{nanos}_{n}", std::process::id());
    let server = server_url();
    connect(&server)
        .await
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let url = match server.rsplit_once('/') {
        Some((base, _)) => format!("{base}/{name}"),
        None => panic!("a database URL ends in /<database>"),
    };
    connect(&url)
        .await
        .batch_execute(include_str!("../schema.sql"))
        .await
        .unwrap();
    url
}

/// A fresh database with the server's own schema and agents' memory
/// installed, and a URL
/// whose connections find it through `search_path`.
// Each test file compiles this module on its own, and not all use it.
#[allow(dead_code)]
pub async fn fresh_runtime_db() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let n = MADE.fetch_add(1, Ordering::Relaxed);
    let name = format!("control_plane_rt_{}_{nanos}_{n}", std::process::id());
    let server = server_url();
    connect(&server)
        .await
        .batch_execute(&format!("CREATE DATABASE {name}"))
        .await
        .unwrap();
    let url = match server.rsplit_once('/') {
        Some((base, _)) => format!("{base}/{name}"),
        None => panic!("a database URL ends in /<database>"),
    };
    agentfellows_control_plane::schema::migrate(&mut connect(&url).await)
        .await
        .unwrap();
    // Agents' memory, which a run's end writes to.
    agent_lore::migrate(&mut connect(&url).await).await.unwrap();
    format!(
        "{url}?options=-csearch_path%3D{}",
        agentfellows_control_plane::schema::SEARCH_PATH
    )
}
