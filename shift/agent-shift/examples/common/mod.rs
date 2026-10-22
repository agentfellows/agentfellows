//! What every example shares: a database with agent-shift's schema, and a
//! name for this run, so an example can be run again and again.
//!
//! The examples use the Postgres from the repository's `compose.yaml`
//! (`docker compose up -d --wait`), or `DATABASE_URL`. They connect as its
//! superuser to keep the setup short; an application runs agent-shift as a
//! role that can only read and write rows (see `agent_shift::grant_sql`).

#![allow(dead_code)] // each example uses a different part

use tokio_postgres::NoTls;

pub fn database_url() -> String {
    std::env::var("DATABASE_URL")
        .unwrap_or("postgres://postgres:postgres@127.0.0.1:5434/postgres".to_string())
}

/// Installs or updates agent-shift's schema. Safe to run every time.
pub async fn migrate(url: &str) {
    let (mut client, connection) = tokio_postgres::connect(url, NoTls)
        .await
        .unwrap_or_else(|e| {
            panic!("connect to {url}: {e}\nStart Postgres with: docker compose up -d --wait")
        });
    tokio::spawn(connection);
    agent_shift::migrate(&mut client).await.expect("migrate");
}

/// A suffix that makes this run's agents new, so a rerun starts clean.
pub fn run_id() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    format!("{seconds}")
}
