//! Helpers shared by the tests: a scratch directory, a server in this
//! process, and the `agent-post` binary as a separate process the test can
//! kill.

#![allow(dead_code)] // each test file uses a different part of this module

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use agent_post::store::{DEFAULT_NAMESPACE, Store};
use agent_post_client::Client;

/// A directory and a database of the test's own, removed when the test
/// passes. The database is a SQLite file in the directory, or, with
/// `AGENT_POST_TEST_POSTGRES` set to a Postgres superuser's URL, a fresh
/// Postgres database (RFC 0006): the same tests run on both. With
/// `AGENT_POST_TEST_LIBRARY` set too, the Postgres database is used as an
/// application's would be, agent-post's tables in their own schema.
pub struct Scratch {
    pub dir: PathBuf,
    database: String,
    postgres: Option<(String, String)>,
}

impl Scratch {
    pub async fn new(name: &str) -> Scratch {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let tag = format!("{name}-{}-{nanos}", std::process::id());
        let dir = std::env::temp_dir().join(format!("agent-post-{tag}"));
        std::fs::create_dir_all(&dir).unwrap();
        match std::env::var("AGENT_POST_TEST_POSTGRES") {
            Ok(admin) => {
                let db = format!("ap_{}", tag.replace('-', "_"));
                admin_sql(&admin, &format!("CREATE DATABASE {db}")).await;
                let (head, _) = admin.rsplit_once('/').expect("a URL ending in /database");
                let mut database = format!("{head}/{db}");
                // As a library (RFC 0021 step 1): the tables installed by
                // the application's migration, in agent-post's schema, and
                // the store opened there.
                if std::env::var("AGENT_POST_TEST_LIBRARY").is_ok() {
                    let (mut client, connection) =
                        tokio_postgres::connect(&database, tokio_postgres::NoTls)
                            .await
                            .unwrap();
                    tokio::spawn(connection);
                    let tx = client.transaction().await.unwrap();
                    agent_post::store::migrate_in(&tx).await.unwrap();
                    tx.commit().await.unwrap();
                    database = agent_post::store::in_schema(&database);
                }
                Scratch {
                    dir,
                    database,
                    postgres: Some((admin, db)),
                }
            }
            Err(_) => Scratch {
                database: dir.join("agent-post.db").to_string_lossy().into_owned(),
                dir,
                postgres: None,
            },
        }
    }

    /// The database's location: a file path or a `postgres://` URL.
    pub fn db(&self) -> String {
        self.database.clone()
    }

    pub fn is_postgres(&self) -> bool {
        self.postgres.is_some()
    }

    pub async fn remove(self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        if let Some((admin, db)) = self.postgres {
            admin_sql(
                &admin,
                &format!("DROP DATABASE IF EXISTS {db} WITH (FORCE)"),
            )
            .await;
        }
    }
}

async fn admin_sql(admin: &str, sql: &str) {
    let (client, connection) = tokio_postgres::connect(admin, tokio_postgres::NoTls)
        .await
        .unwrap_or_else(|e| {
            panic!("connect {admin}: {e}\nStart Postgres with: docker compose up -d --wait")
        });
    tokio::spawn(connection);
    client.batch_execute(sql).await.unwrap();
}

/// A server in this process on a free port, with the default namespace and
/// a key. The store is returned too, for a test to set up what the API
/// cannot, such as a second namespace.
pub struct Local {
    pub url: String,
    pub key: String,
    pub store: Store,
}

impl Local {
    pub async fn start(scratch: &Scratch) -> Local {
        let store = Store::open(&scratch.db()).await.unwrap();
        store.create_namespace(DEFAULT_NAMESPACE).await.unwrap();
        let key = store.create_key(DEFAULT_NAMESPACE, "test").await.unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let served = store.clone();
        tokio::spawn(agent_post::server::serve(
            served,
            listener,
            std::future::pending(),
        ));
        Local { url, key, store }
    }

    pub fn client(&self) -> Client {
        Client::new(&self.url, &self.key)
    }
}

/// The binary's path, which Cargo gives integration tests.
pub fn binary() -> &'static str {
    env!("CARGO_BIN_EXE_agent-post")
}

/// `agent-post init` on a database, returning the key it printed.
pub fn init(db: &str) -> String {
    let out = Command::new(binary())
        .args(["init", "--db", db])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

/// A free port on this machine, for a server process to listen on.
pub fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// `agent-post serve` as a separate process.
pub struct Process {
    child: Child,
    pub url: String,
}

impl Process {
    pub async fn serve(db: &str, port: u16) -> Process {
        let addr = format!("127.0.0.1:{port}");
        let child = Command::new(binary())
            .args(["serve", "--addr", &addr, "--db", db])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let process = Process {
            child,
            url: format!("http://{addr}"),
        };
        let client = Client::new(&process.url, "");
        let deadline = Instant::now() + Duration::from_secs(20);
        while client.health().await.is_err() {
            assert!(Instant::now() < deadline, "the server did not start");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        process
    }

    /// SIGKILL, as a crash would: no shutdown code runs.
    pub fn kill(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        self.kill();
    }
}
