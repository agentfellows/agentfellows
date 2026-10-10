//! A database of its own for each test.

use std::time::{SystemTime, UNIX_EPOCH};

use deadpool_postgres::{Config, Pool, Runtime};
use tokio_postgres::{Client, NoTls};

/// The server tests use: `docker compose up -d --wait` starts it.
pub fn server_url() -> String {
    std::env::var("AGENT_COFFER_TEST_DATABASE_URL")
        .unwrap_or_else(|_| "postgres://postgres:postgres@127.0.0.1:5436/postgres".into())
}

pub async fn connect(url: &str) -> Client {
    let (client, conn) = tokio_postgres::connect(url, NoTls)
        .await
        .expect("Postgres for tests: docker compose up -d --wait");
    tokio::spawn(conn);
    client
}

pub fn pool(url: &str) -> Pool {
    let cfg = Config {
        url: Some(url.to_string()),
        ..Config::default()
    };
    cfg.create_pool(Some(Runtime::Tokio1), NoTls).unwrap()
}

/// A fresh database with agent-coffer's schema installed, and its URL.
pub async fn fresh_db() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let name = format!("coffer_test_{}_{nanos}", std::process::id());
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
    let mut owner = connect(&url).await;
    agent_coffer::schema::migrate(&mut owner).await.unwrap();
    url
}
