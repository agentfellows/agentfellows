//! Helpers shared by the tests: a scratch directory, a server in this
//! process, and the `agent-post` binary as a separate process the test can
//! kill.

#![allow(dead_code)] // each test file uses a different part of this module

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use agent_post::store::{DEFAULT_NAMESPACE, Store};
use agent_post_client::Client;

/// A directory of the test's own, removed when the test passes.
pub struct Scratch {
    pub dir: PathBuf,
}

impl Scratch {
    pub fn new(name: &str) -> Scratch {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("agent-post-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Scratch { dir }
    }

    pub fn db(&self) -> PathBuf {
        self.dir.join("agent-post.db")
    }

    pub fn remove(self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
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
        let store = Store::open(&scratch.db()).unwrap();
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
pub fn init(db: &Path) -> String {
    let out = Command::new(binary())
        .args(["init", "--db"])
        .arg(db)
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
    pub async fn serve(db: &Path, port: u16) -> Process {
        let addr = format!("127.0.0.1:{port}");
        let child = Command::new(binary())
            .args(["serve", "--addr", &addr, "--db"])
            .arg(db)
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
