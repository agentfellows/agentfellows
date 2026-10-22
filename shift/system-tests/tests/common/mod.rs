//! Helpers shared by the tests: a fresh database per test, and worker
//! processes that a test can kill.

#![allow(dead_code)] // each test file uses a different part of this module

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio_postgres::{Client, NoTls};

/// The superuser URL of the Postgres in compose.yaml, unless overridden.
const DEFAULT_ADMIN_URL: &str = "postgres://postgres:postgres@127.0.0.1:5434/postgres";
pub const OWNER: &str = "agent_shift_test_owner";
pub const RUNTIME: &str = "agent_shift_test_runtime";

/// A database of the test's own, with agent-shift's schema applied by the
/// owner role and rows granted to the runtime role.
pub struct TestDb {
    pub name: String,
    admin_url: String,
    pub runtime_url: String,
    pub owner_url: String,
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
fn url_for(admin: &str, db: &str, user: Option<&str>) -> String {
    let (head, _) = admin
        .rsplit_once('/')
        .expect("a database URL ends with /dbname");
    match user {
        None => format!("{head}/{db}"),
        Some(u) => {
            let rest = head
                .split_once('@')
                .map(|(_, r)| r)
                .expect("a URL with user@host");
            format!("postgres://{u}:{u}@{rest}/{db}")
        }
    }
}

impl TestDb {
    /// A database with agent-shift's schema installed and granted.
    pub async fn new() -> TestDb {
        let db = TestDb::empty().await;
        let mut owner = connect(&db.owner_url).await;
        agent_shift::migrate(&mut owner).await.unwrap();
        owner
            .batch_execute(&agent_shift::grant_sql(RUNTIME))
            .await
            .unwrap();
        db.add_test_tables().await;
        db
    }

    /// A database with nothing installed: the owner may create, the runtime
    /// role may connect, and nothing more.
    pub async fn empty() -> TestDb {
        let admin_url =
            std::env::var("AGENT_SHIFT_TEST_DATABASE_URL").unwrap_or(DEFAULT_ADMIN_URL.to_string());
        let admin = connect(&admin_url).await;
        admin
            .batch_execute("SELECT pg_advisory_lock(hashtext('agent-shift testdb roles'))")
            .await
            .unwrap();
        for role in [OWNER, RUNTIME] {
            admin
                .batch_execute(&format!(
                    "DO $$ BEGIN IF NOT EXISTS (SELECT FROM pg_roles WHERE rolname = '{role}')
                     THEN CREATE ROLE {role} LOGIN PASSWORD '{role}'; END IF; END $$"
                ))
                .await
                .unwrap();
        }
        admin
            .batch_execute("SELECT pg_advisory_unlock(hashtext('agent-shift testdb roles'))")
            .await
            .unwrap();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let name = format!(
            "agent_shift_rs_{}_{}",
            std::process::id(),
            nanos % 1_000_000_000
        );
        admin
            .batch_execute(&format!("CREATE DATABASE {name} OWNER {OWNER}"))
            .await
            .unwrap();

        let db = TestDb {
            owner_url: url_for(&admin_url, &name, Some(OWNER)),
            runtime_url: url_for(&admin_url, &name, Some(RUNTIME)),
            admin_url,
            name,
        };
        let owner = connect(&db.owner_url).await;
        owner
            .batch_execute("REVOKE ALL ON SCHEMA public FROM PUBLIC")
            .await
            .unwrap();
        db
    }

    /// Where the test worker's executor records what it did.
    async fn add_test_tables(&self) {
        let owner = connect(&self.owner_url).await;
        owner
            .batch_execute(&format!(
                "CREATE SCHEMA test;
                 CREATE TABLE test.runs (id bigserial PRIMARY KEY, key text NOT NULL, agent text NOT NULL,
                     attempt int NOT NULL, at timestamptz NOT NULL DEFAULT clock_timestamp());
                 CREATE TABLE test.violations (id bigserial PRIMARY KEY, what text NOT NULL);
                 GRANT USAGE ON SCHEMA test TO {RUNTIME};
                 GRANT SELECT, INSERT ON ALL TABLES IN SCHEMA test TO {RUNTIME};
                 GRANT USAGE ON ALL SEQUENCES IN SCHEMA test TO {RUNTIME};"
            ))
            .await
            .unwrap();
    }

    /// A connection as the runtime role.
    pub async fn runtime(&self) -> Client {
        connect(&self.runtime_url).await
    }

    /// A copy of the database as it is now, as a restore from a backup
    /// taken at this moment would give. Nothing may be connected to it: the
    /// copy waits for connections that are closing.
    pub async fn restore_copy(&self) -> TestDb {
        let admin = connect(&self.admin_url).await;
        let name = format!("{}_restored", self.name);
        let mut tries = 0;
        loop {
            let copied = admin
                .batch_execute(&format!(
                    "CREATE DATABASE {name} TEMPLATE {} OWNER {OWNER}",
                    self.name
                ))
                .await;
            match copied {
                Ok(()) => break,
                // "source database is being accessed by other users": a
                // killed worker's connection takes a moment to go.
                Err(_) if tries < 50 => {
                    tries += 1;
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(e) => panic!("copy {}: {e}", self.name),
            }
        }
        TestDb {
            owner_url: url_for(&self.admin_url, &name, Some(OWNER)),
            runtime_url: url_for(&self.admin_url, &name, Some(RUNTIME)),
            admin_url: self.admin_url.clone(),
            name,
        }
    }

    /// Drops the database. Called at the end of a test that passed; a failed
    /// test leaves its database behind for inspection.
    pub async fn drop(self) {
        let admin = connect(&self.admin_url).await;
        admin
            .batch_execute(&format!(
                "DROP DATABASE IF EXISTS {} WITH (FORCE)",
                self.name
            ))
            .await
            .unwrap();
    }
}

/// Runs a query that returns one bigint.
pub async fn count(c: &Client, sql: &str) -> i64 {
    c.query_one(sql, &[])
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .get(0)
}

/// Polls until cond holds, or panics after timeout.
pub async fn eventually<F, Fut>(timeout: Duration, what: &str, mut cond: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let deadline = Instant::now() + timeout;
    while !cond().await {
        if Instant::now() > deadline {
            panic!("timed out waiting for {what}");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The worker binary's path. Cargo gives it to integration tests at compile
/// time when it builds them to run; `cargo clippy` does not, so the path is
/// also worked out from where the test binary is: target/<profile>/deps/<test>
/// beside target/<profile>/shift-worker.
fn worker_path() -> std::path::PathBuf {
    if let Some(path) = option_env!("CARGO_BIN_EXE_shift-worker") {
        return path.into();
    }
    let test = std::env::current_exe().expect("the test binary's path");
    test.parent()
        .and_then(|deps| deps.parent())
        .expect("target/<profile>/deps")
        .join("shift-worker")
}

/// A test worker process (src/bin/shift-worker.rs).
pub struct Worker {
    child: Child,
    lines: Arc<Mutex<Vec<String>>>,
}

impl Worker {
    /// Starts the worker with the given environment variables.
    pub fn start(env: &[(&str, &str)]) -> Worker {
        let mut cmd = Command::new(worker_path());
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        for (k, v) in env {
            cmd.env(k, v);
        }
        let mut child = cmd.spawn().expect("start the worker");
        let lines = Arc::new(Mutex::new(Vec::new()));
        for out in [
            Box::new(child.stdout.take().unwrap()) as Box<dyn std::io::Read + Send>,
            Box::new(child.stderr.take().unwrap()),
        ] {
            let lines = lines.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines().map_while(Result::ok) {
                    lines.lock().unwrap().push(line);
                }
            });
        }
        Worker { child, lines }
    }

    /// Waits until the worker has printed a line containing needle, and
    /// returns that line.
    pub async fn wait_for(&mut self, needle: &str, timeout: Duration) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(l) = self
                .lines
                .lock()
                .unwrap()
                .iter()
                .find(|l| l.contains(needle))
            {
                return l.clone();
            }
            if Instant::now() > deadline {
                panic!(
                    "the worker did not print {needle:?} within {timeout:?}:\n{}",
                    self.output()
                );
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits for the process to exit on its own, as it does at a kill point.
    pub async fn wait_exit(&mut self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        while self.child.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                panic!("the worker did not exit:\n{}", self.output());
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// SIGKILL, as a crash would. No destructor or shutdown code runs.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    /// SIGINT, as a deploy would, then waits for it to exit.
    pub async fn stop(&mut self) {
        let _ = Command::new("kill")
            .args(["-INT", &self.child.id().to_string()])
            .status();
        self.wait_exit(Duration::from_secs(15)).await;
    }

    pub fn output(&self) -> String {
        self.lines.lock().unwrap().join("\n")
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
