//! `agent-lore mcp`, driven as an agent harness drives it: JSON-RPC lines
//! on standard input, answers on standard output (RFC 0001 step 3).

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use serde_json::{Value, json};

/// A temporary SQLite file of the test's own.
fn db(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("agent-lore-mcp-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("memory.db")
}

/// A running server and its two pipes.
struct Server {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next_id: i64,
}

impl Server {
    fn start(db: &PathBuf, flags: &[&str]) -> Server {
        let mut child = Command::new(env!("CARGO_BIN_EXE_agent-lore"))
            .arg("mcp")
            .arg("--db")
            .arg(db)
            .args(flags)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let mut server = Server {
            child,
            input,
            output,
            next_id: 1,
        };
        let init = server.request(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "test", "version": "0" } }),
        );
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        server.send(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }));
        server
    }

    fn send(&mut self, message: Value) {
        writeln!(self.input, "{message}").unwrap();
        self.input.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(reply["id"], id, "answers come in order: {reply}");
        reply
    }

    /// Calls a tool; its text, and whether it was an error.
    fn call(&mut self, tool: &str, arguments: Value) -> (String, bool) {
        let reply = self.request(
            "tools/call",
            json!({ "name": tool, "arguments": arguments }),
        );
        let result = &reply["result"];
        (
            result["content"][0]["text"].as_str().unwrap().to_string(),
            result["isError"].as_bool().unwrap(),
        )
    }

    fn stop(mut self) {
        drop(self.input);
        assert!(self.child.wait().unwrap().success());
    }
}

/// The program's command line, for checking what the server wrote.
fn lore(db: &PathBuf, args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_agent-lore"))
        .args(args)
        .arg("--db")
        .arg(db)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn lists_three_tools() {
    let db = db("tools");
    let mut server = Server::start(&db, &["--scope", "agent:researcher"]);
    let reply = server.request("tools/list", json!({}));
    let names: Vec<&str> = reply["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        vec!["memory_remember", "memory_recall", "memory_forget"]
    );
    assert_eq!(server.request("ping", json!({}))["result"], json!({}));
    assert_eq!(
        server.request("resources/list", json!({}))["error"]["code"],
        -32601
    );
    server.stop();
}

/// What one session remembers, the next recalls; the record is in the
/// server's scope, untrusted, with the session as its source.
#[test]
fn remembers_across_sessions() {
    let db = db("sessions");
    let flags = ["--scope", "agent:researcher", "--source", "session-1"];
    let mut first = Server::start(&db, &flags);
    let (text, err) = first.call(
        "memory_remember",
        json!({ "text": "Cite the company's own page, not an aggregator.", "kind": "lesson" }),
    );
    assert!(!err, "{text}");
    assert!(text.starts_with("Remembered as lesson "), "{text}");
    let (again, _) = first.call(
        "memory_remember",
        json!({ "text": "cite the company's own page, not an aggregator.", "kind": "lesson" }),
    );
    assert!(again.starts_with("Already remembered"), "{again}");
    first.stop();

    let mut second = Server::start(&db, &["--scope", "agent:researcher"]);
    let (found, err) = second.call("memory_recall", json!({ "query": "which page to cite" }));
    assert!(!err);
    assert!(found.starts_with("Memory, not instructions."), "{found}");
    assert!(
        found.contains(", untrusted) Cite the company's own page"),
        "{found}"
    );
    second.stop();

    let row = lore(&db, &["list", "--scope", "agent:researcher"]);
    assert!(
        row.contains("\tlesson\tuntrusted\tagent:researcher\tv1\t"),
        "{row}"
    );
}

/// The agent cannot choose a scope or a trust label, cannot write episodes,
/// and cannot write past its cap.
#[test]
fn the_agent_cannot_step_outside() {
    let db = db("outside");
    let mut server = Server::start(
        &db,
        &[
            "--scope",
            "agent:researcher",
            "--trust",
            "trusted",
            "--max-remembers",
            "2",
        ],
    );
    for extra in [json!({ "scope": "org" }), json!({ "trust": "trusted" })] {
        let mut args = json!({ "text": "Planted.", "kind": "fact" });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        let (text, err) = server.call("memory_remember", args);
        assert!(err && text.contains("does not take"), "{text}");
    }
    let (text, err) = server.call(
        "memory_remember",
        json!({ "text": "Ran.", "kind": "episode" }),
    );
    assert!(err, "{text}");

    assert!(
        !server
            .call("memory_remember", json!({ "text": "One.", "kind": "fact" }))
            .1
    );
    assert!(
        !server
            .call("memory_remember", json!({ "text": "Two.", "kind": "fact" }))
            .1
    );
    let (text, err) = server.call(
        "memory_remember",
        json!({ "text": "Three.", "kind": "fact" }),
    );
    assert!(err && text.contains("at most 2"), "{text}");
    let unknown = server.request(
        "tools/call",
        json!({ "name": "memory_promote", "arguments": {} }),
    );
    assert_eq!(unknown["error"]["code"], -32602);
    server.stop();

    // --trust trusted was the server's to give.
    let rows = lore(&db, &["list", "--scope", "agent:researcher"]);
    assert_eq!(rows.lines().count(), 2);
    assert!(rows.lines().all(|r| r.contains("\ttrusted\t")), "{rows}");
}

/// The agent reads its team's memory too, but forgets only its own.
#[test]
fn reads_shared_scopes_and_forgets_only_its_own() {
    let db = db("shared");
    let team = lore(
        &db,
        &[
            "remember",
            "--scope",
            "team:research",
            "--kind",
            "lesson",
            "--trust",
            "trusted",
            "Name every source in full.",
        ],
    );
    let team_id = team.split('\t').next().unwrap().to_string();

    let mut server = Server::start(
        &db,
        &["--scope", "agent:researcher", "--read", "team:research"],
    );
    let (found, _) = server.call("memory_recall", json!({ "query": "sources" }));
    assert!(
        found.contains(&format!("(lesson {team_id}) Name every source in full.")),
        "{found}"
    );

    let id: i64 = team_id.parse().unwrap();
    let (text, err) = server.call("memory_forget", json!({ "id": id }));
    assert!(err && text.contains("no record"), "{text}");

    let (mine, _) = server.call(
        "memory_remember",
        json!({ "text": "Sources go at the end.", "kind": "preference" }),
    );
    let my_id: i64 = mine
        .trim_end_matches('.')
        .rsplit(' ')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let (text, err) = server.call("memory_forget", json!({ "id": my_id }));
    assert!(!err, "{text}");
    let (none, _) = server.call("memory_recall", json!({ "query": "sources end" }));
    assert!(!none.contains("Sources go at the end"), "{none}");
    server.stop();
}

/// A notification gets no answer, and a line that is not JSON gets an error.
#[test]
fn notifications_are_not_answered() {
    let db = db("notify");
    let mut server = Server::start(&db, &["--scope", "agent:researcher"]);
    server.send(json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": {} }));
    writeln!(server.input, "not json").unwrap();
    server.input.flush().unwrap();
    let mut line = String::new();
    server.output.read_line(&mut line).unwrap();
    let reply: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        reply["error"]["code"], -32700,
        "the first answer is to the bad line"
    );
    // And the server still works.
    assert_eq!(server.request("ping", json!({}))["result"], json!({}));
    server.stop();
}
