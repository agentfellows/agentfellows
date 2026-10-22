//! Helpers shared by the tests: a fresh database per test, with
//! agent-herald installed by the owning role and granted to the
//! application's role.

#![allow(dead_code)] // each test file uses a different part of this module

use std::time::SystemTime;

use deadpool_postgres::{Manager, Pool};
use tokio_postgres::{Client, NoTls};

/// The superuser URL of the Postgres in compose.yaml, unless overridden.
const DEFAULT_ADMIN_URL: &str = "postgres://postgres:postgres@127.0.0.1:5437/postgres";
pub const OWNER: &str = "agent_herald_test_owner";
pub const APP: &str = "agent_herald_test_app";

/// A database of the test's own.
pub struct TestDb {
    pub owner_url: String,
    pub app_url: String,
}

/// Connects and drives the connection in the background.
pub async fn connect(url: &str) -> Client {
    let (client, conn) = tokio_postgres::connect(url, NoTls)
        .await
        .unwrap_or_else(|e| {
            panic!("connect {url}: {e}\nStart Postgres with: docker compose up -d --wait")
        });
    tokio::spawn(async move {
        let _ = conn.await;
    });
    client
}

/// The URL of the same server with another database and user.
fn url_for(admin: &str, db: &str, user: &str) -> String {
    let (head, _) = admin
        .rsplit_once('/')
        .expect("a database URL ends with /dbname");
    let rest = head
        .split_once('@')
        .map(|(_, r)| r)
        .expect("a URL with user@host");
    format!("postgres://{user}:{user}@{rest}/{db}")
}

impl TestDb {
    /// A database with agent-herald's schema installed and granted.
    pub async fn new() -> TestDb {
        let db = TestDb::empty().await;
        let mut owner = connect(&db.owner_url).await;
        agent_herald::migrate(&mut owner).await.unwrap();
        owner
            .batch_execute(&agent_herald::grant_sql(APP))
            .await
            .unwrap();
        db
    }

    /// A database with nothing installed.
    pub async fn empty() -> TestDb {
        let admin_url = std::env::var("AGENT_HERALD_TEST_DATABASE_URL")
            .unwrap_or(DEFAULT_ADMIN_URL.to_string());
        let admin = connect(&admin_url).await;
        // Tests run at once; the lock keeps two from creating a role together.
        admin
            .batch_execute("SELECT pg_advisory_lock(hashtext('agent-herald testdb roles'))")
            .await
            .unwrap();
        for role in [OWNER, APP] {
            admin
                .batch_execute(&format!(
                    "DO $$ BEGIN IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = '{role}')
                     THEN CREATE ROLE {role} LOGIN PASSWORD '{role}'; END IF; END $$"
                ))
                .await
                .unwrap();
        }
        admin
            .batch_execute("SELECT pg_advisory_unlock(hashtext('agent-herald testdb roles'))")
            .await
            .unwrap();
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let name = format!(
            "agent_herald_{}_{}",
            std::process::id(),
            nanos % 1_000_000_000
        );
        admin
            .batch_execute(&format!("CREATE DATABASE {name} OWNER {OWNER}"))
            .await
            .unwrap();
        TestDb {
            owner_url: url_for(&admin_url, &name, OWNER),
            app_url: url_for(&admin_url, &name, APP),
        }
    }

    /// A connection as the application's role.
    pub async fn app(&self) -> Client {
        connect(&self.app_url).await
    }

    /// A pool as the application's role, for a worker.
    pub fn pool(&self) -> Pool {
        let config: tokio_postgres::Config = self.app_url.parse().unwrap();
        let manager = Manager::new(config, NoTls);
        Pool::builder(manager).max_size(4).build().unwrap()
    }
}

/// A moment given as RFC 3339 text, such as "2026-07-01T23:30:00Z".
pub fn at(s: &str) -> SystemTime {
    let t: jiff::Timestamp = s.parse().unwrap();
    SystemTime::from(t)
}
