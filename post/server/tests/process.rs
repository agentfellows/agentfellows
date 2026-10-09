//! The `agent-post` binary as its own process: killed after a send, and
//! used as a command-line client.

mod common;

use std::process::Command;

use agent_post_client::{Client, Send};
use common::{Process, Scratch, binary, free_port, init};

/// Exit criterion: the server is killed right after a send returned
/// success, and after a restart the message is in the inbox. Also: the
/// server is one binary with one SQLite database.
#[tokio::test]
async fn a_send_that_returned_survives_a_kill() {
    let scratch = Scratch::new("kill").await;
    let key = init(&scratch.db());
    let port = free_port();
    let mut server = Process::serve(&scratch.db(), port).await;
    let post = Client::new(&server.url, &key);
    post.put_address("planner-1").await.unwrap();
    post.put_address("writer-2").await.unwrap();
    let mut sent = Vec::new();
    for i in 0..20 {
        let s = post
            .send(&Send::new(
                &format!("k-{i}"),
                "planner-1",
                "writer-2",
                "note",
                &format!("message {i}"),
            ))
            .await
            .unwrap();
        sent.push(s.message.id);
    }
    // No pause: the kill comes straight after the last send returned.
    server.kill();

    let server = Process::serve(&scratch.db(), port).await;
    let post = Client::new(&server.url, &key);
    let inbox: Vec<String> = post
        .fetch("writer-2", Some(100))
        .await
        .unwrap()
        .into_iter()
        .map(|d| d.message.id)
        .collect();
    assert_eq!(inbox, sent, "every message, in the order sent");

    if !scratch.is_postgres() {
        let files: Vec<String> = std::fs::read_dir(&scratch.dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            files.iter().all(|f| f.starts_with("agent-post.db")),
            "nothing but the database (and SQLite's own -wal and -shm beside it): {files:?}"
        );
    }
    drop(server);
    scratch.remove().await;
}

/// The binary as a command-line client: add addresses, send, list, fetch,
/// acknowledge.
#[tokio::test]
async fn the_command_line_client_sends_and_reads() {
    let scratch = Scratch::new("cli").await;
    let key = init(&scratch.db());
    let server = Process::serve(&scratch.db(), free_port()).await;
    let run = |args: &[&str]| -> serde_json::Value {
        let out = Command::new(binary())
            .args(args)
            .env("AGENT_POST_URL", &server.url)
            .env("AGENT_POST_KEY", &key)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    };
    run(&["address", "add", "planner-1"]);
    run(&["address", "add", "writer-2"]);
    let sent = run(&[
        "send",
        "--from",
        "planner-1",
        "--to",
        "writer-2",
        "--body",
        "hello",
        "--key",
        "k-1",
    ]);
    let id = sent["id"].as_str().unwrap().to_string();
    assert_eq!(
        run(&[
            "send",
            "--from",
            "planner-1",
            "--to",
            "writer-2",
            "--body",
            "hello",
            "--key",
            "k-1"
        ])["duplicate"],
        true
    );
    assert_eq!(run(&["inbox", "writer-2"])[0]["state"], "delivered");
    let fetched = run(&["fetch", "writer-2"]);
    assert_eq!(fetched[0]["body"], "hello");
    assert_eq!(fetched[0]["state"], "read");
    assert_eq!(run(&["ack", "writer-2", &id])["acknowledged"], 1);
    assert_eq!(
        run(&["inbox", "writer-2", "--state", "acknowledged"])[0]["id"],
        id.as_str()
    );
    let addresses = run(&["address", "list"]);
    assert_eq!(addresses.as_array().unwrap().len(), 2);

    // Rooms: a post that tags one member reaches only that member's inbox.
    run(&["room", "add", "team", "--topic", "release news"]);
    run(&["room", "join", "team", "planner-1"]);
    run(&["room", "join", "team", "writer-2"]);
    let posted = run(&[
        "room",
        "post",
        "team",
        "--from",
        "planner-1",
        "--body",
        "bench is in",
        "--mention",
        "writer-2",
    ]);
    assert_eq!(posted["mentions"][0], "writer-2");
    let read = run(&["room", "read", "team"]);
    assert_eq!(read[0]["body"], "bench is in");
    assert_eq!(run(&["room", "list"])[0]["posts"], 1);
    assert_eq!(run(&["fetch", "writer-2"])[0]["body"], "bench is in");

    // A second namespace, made from the command line, with its own key.
    let made = Command::new(binary())
        .args(["namespace", "create", "team-b", "--db", &scratch.db()])
        .output()
        .unwrap();
    assert!(
        made.status.success(),
        "{}",
        String::from_utf8_lossy(&made.stderr)
    );
    let team_b = String::from_utf8(made.stdout).unwrap().trim().to_string();
    let other = agent_post_client::Client::new(&server.url, &team_b);
    assert!(
        other.addresses().await.unwrap().is_empty(),
        "a namespace of its own"
    );
    let listed = Command::new(binary())
        .args([
            "key",
            "list",
            "--namespace",
            "team-b",
            "--db",
            &scratch.db(),
        ])
        .output()
        .unwrap();
    let keys: serde_json::Value = serde_json::from_slice(&listed.stdout).unwrap();
    let id = keys[0]["id"].as_str().unwrap().to_string();
    let revoked = Command::new(binary())
        .args([
            "key",
            "revoke",
            &id,
            "--namespace",
            "team-b",
            "--db",
            &scratch.db(),
        ])
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&revoked.stdout).contains("true"));
    assert_eq!(
        other.addresses().await.unwrap_err().code(),
        Some("unauthorized")
    );

    let no_key = Command::new(binary())
        .args(["address", "list"])
        .env_remove("AGENT_POST_KEY")
        .output()
        .unwrap();
    assert!(!no_key.status.success());
    drop(server);
    scratch.remove().await;
}
