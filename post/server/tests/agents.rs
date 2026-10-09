//! Agents that connect directly (M4): keys for one address, and the MCP
//! server (RFC 0004, RFC 0005).

mod common;

use agent_post_client::{Client, Send};
use common::{Local, Scratch};
use serde_json::{Value, json};

async fn setup(scratch: &Scratch) -> (Local, Client) {
    let local = Local::start(scratch).await;
    let post = local.client();
    for a in ["planner-1", "writer-2", "editor-3"] {
        post.put_address(a).await.unwrap();
    }
    (local, post)
}

/// A JSON-RPC call to the MCP server with a key.
struct Mcp {
    url: String,
    key: String,
    http: reqwest::Client,
    next: i64,
}

impl Mcp {
    fn new(local: &Local, key: &str) -> Mcp {
        Mcp {
            url: format!("{}/v1/mcp", local.url),
            key: key.to_string(),
            http: reqwest::Client::new(),
            next: 1,
        }
    }

    async fn raw(&self, body: Value) -> reqwest::Response {
        self.http
            .post(&self.url)
            .bearer_auth(&self.key)
            .json(&body)
            .send()
            .await
            .unwrap()
    }

    async fn rpc(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let body = json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params });
        self.raw(body).await.json().await.unwrap()
    }

    /// Calls a tool; returns its result (`structuredContent`, or the error
    /// text) and whether it was an error.
    async fn tool(&mut self, name: &str, arguments: Value) -> (Value, bool) {
        let answer = self
            .rpc(
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            )
            .await;
        let result = &answer["result"];
        assert!(result.is_object(), "a result: {answer}");
        let is_error = result["isError"].as_bool().unwrap();
        let value = if is_error {
            result["content"][0]["text"].clone()
        } else {
            result["structuredContent"].clone()
        };
        (value, is_error)
    }
}

/// Exit criterion: an agent using the MCP server with a key for its address
/// can read and acknowledge its own inbox and send as itself.
#[tokio::test]
async fn an_agent_reads_acknowledges_and_sends_through_mcp() {
    let scratch = Scratch::new("mcp").await;
    let (local, post) = setup(&scratch).await;
    let key = post.create_key("writer-2").await.unwrap();
    let sent = post
        .send(&Send::new(
            "k-1",
            "planner-1",
            "writer-2",
            "request",
            "Draft the notes.",
        ))
        .await
        .unwrap()
        .message;
    let mut mcp = Mcp::new(&local, &key);

    let init = mcp
        .rpc(
            "initialize",
            json!({ "protocolVersion": "2025-06-18", "capabilities": {} }),
        )
        .await;
    assert_eq!(init["result"]["serverInfo"]["name"], "agent-post");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    let names: Vec<String> = mcp.rpc("tools/list", json!({})).await["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        names,
        [
            "inbox_fetch",
            "inbox_list",
            "inbox_ack",
            "send",
            "thread_read",
            "room_list",
            "room_read",
            "room_post",
            "whoami"
        ]
    );

    assert_eq!(mcp.tool("whoami", json!({})).await.0["address"], "writer-2");
    let (mail, _) = mcp.tool("inbox_fetch", json!({})).await;
    assert_eq!(mail["deliveries"][0]["message"]["body"], "Draft the notes.");
    assert_eq!(mail["deliveries"][0]["state"], "read");
    let (acked, _) = mcp.tool("inbox_ack", json!({ "ids": [sent.id] })).await;
    assert_eq!(acked["acknowledged"], 1);

    let (reply, error) = mcp
        .tool("send", json!({ "recipient": "planner-1", "body": "Done.", "kind": "reply", "in_reply_to": sent.id, "dedup_key": "r-1" }))
        .await;
    assert!(!error);
    assert_eq!(reply["message"]["sender"], "writer-2", "sent as itself");
    assert_eq!(reply["message"]["hops"], 1);
    let got = post.fetch("planner-1", None).await.unwrap();
    assert_eq!(
        (got[0].message.sender.as_str(), got[0].message.body.as_str()),
        ("writer-2", "Done.")
    );
    let (thread, _) = mcp
        .tool("thread_read", json!({ "thread": sent.thread }))
        .await;
    assert_eq!(thread["messages"].as_array().unwrap().len(), 2);

    // A refusal is a tool result the agent can read, with the API's code.
    let (refusal, error) = mcp
        .tool("send", json!({ "recipient": "nobody", "body": "x" }))
        .await;
    assert!(error);
    assert!(
        refusal.as_str().unwrap().starts_with("unknown_recipient"),
        "{refusal}"
    );
    scratch.remove().await;
}

/// The error code of a call that must fail.
fn code<T: std::fmt::Debug>(result: Result<T, agent_post_client::Error>) -> String {
    result.unwrap_err().code().unwrap().to_string()
}

/// Exit criterion: such an agent cannot read another address's inbox, nor
/// send as another, nor manage the namespace. Its view of messages and
/// threads is its own mail.
#[tokio::test]
async fn a_key_for_one_address_reaches_only_that_address() {
    let scratch = Scratch::new("scoped").await;
    let (local, post) = setup(&scratch).await;
    let key = post.create_key("writer-2").await.unwrap();
    let writer = Client::new(&local.url, &key);
    let to_editor = post
        .send(&Send::new("k-1", "planner-1", "editor-3", "note", "for the editor").thread("t"))
        .await
        .unwrap()
        .message;
    post.send(&Send::new("k-2", "planner-1", "writer-2", "note", "for the writer").thread("t"))
        .await
        .unwrap();

    assert_eq!(code(writer.fetch("editor-3", None).await), "forbidden");
    assert_eq!(
        code(writer.inbox("editor-3", None, None).await),
        "forbidden"
    );
    assert_eq!(
        code(writer.ack("editor-3", &[to_editor.id.as_str()]).await),
        "forbidden"
    );
    assert_eq!(
        code(
            writer
                .send(&Send::new("k-3", "planner-1", "editor-3", "note", "forged"))
                .await
        ),
        "forbidden"
    );
    assert_eq!(code(writer.message(&to_editor.id).await), "not_found");
    assert_eq!(code(writer.put_address("intruder").await), "forbidden");
    assert_eq!(code(writer.put_channel("c").await), "forbidden");
    assert_eq!(code(writer.create_key("editor-3").await), "forbidden");
    assert_eq!(code(writer.hooks().await), "forbidden");
    let limits = post.limits().await.unwrap();
    assert_eq!(code(writer.set_limits(&limits).await), "forbidden");

    let mine = writer.fetch("writer-2", None).await.unwrap();
    assert_eq!(mine[0].message.body, "for the writer");
    let thread = writer.thread("t", None).await.unwrap();
    assert_eq!(thread.len(), 1, "only its own messages in the thread");
    writer
        .send(&Send::new("k-4", "writer-2", "planner-1", "note", "mine"))
        .await
        .unwrap();

    // The MCP server takes keys for one address only.
    let with_namespace_key = Mcp::new(&local, &local.key);
    let answer = with_namespace_key
        .raw(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .await;
    assert_eq!(answer.status().as_u16(), 403);
    scratch.remove().await;
}

/// The MCP transport's edges: notifications, GET, malformed calls.
#[tokio::test]
async fn the_mcp_transport_answers_as_json_rpc() {
    let scratch = Scratch::new("rpc").await;
    let (local, post) = setup(&scratch).await;
    let key = post.create_key("writer-2").await.unwrap();
    let mut mcp = Mcp::new(&local, &key);

    let note = mcp
        .raw(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await;
    assert_eq!(note.status().as_u16(), 202);
    let get = reqwest::Client::new()
        .get(&mcp.url)
        .bearer_auth(&key)
        .send()
        .await
        .unwrap();
    assert_eq!(get.status().as_u16(), 405);
    assert_eq!(mcp.rpc("ping", json!({})).await["result"], json!({}));
    assert_eq!(
        mcp.rpc("resources/list", json!({})).await["error"]["code"],
        -32601
    );
    assert_eq!(
        mcp.rpc("tools/call", json!({ "name": "rm_rf" })).await["error"]["code"],
        -32602
    );
    let extra = mcp
        .rpc(
            "tools/call",
            json!({ "name": "whoami", "arguments": { "as": "editor-3" } }),
        )
        .await;
    assert_eq!(
        extra["error"]["code"], -32602,
        "unknown arguments are refused: {extra}"
    );
    let sender_arg = mcp
        .rpc("tools/call", json!({ "name": "send", "arguments": { "recipient": "planner-1", "body": "x", "sender": "editor-3" } }))
        .await;
    assert_eq!(
        sender_arg["error"]["code"], -32602,
        "there is no sender argument"
    );
    let not_json = reqwest::Client::new()
        .post(&mcp.url)
        .bearer_auth(&key)
        .body("{")
        .send()
        .await
        .unwrap()
        .json::<Value>()
        .await
        .unwrap();
    assert_eq!(not_json["error"]["code"], -32700);
    scratch.remove().await;
}

/// Keys can be listed, never shown, and revoked: a revoked key is refused
/// at once, on the API and the MCP server (ADR 0006). A key for one address
/// can do neither.
#[tokio::test]
async fn keys_are_listed_without_their_secret_and_can_be_revoked() {
    let scratch = Scratch::new("revoke").await;
    let (local, post) = setup(&scratch).await;
    let writer_key = post.create_key("writer-2").await.unwrap();
    let keys = post.keys().await.unwrap();
    assert_eq!(keys.len(), 2, "the namespace key and the writer's");
    let writers = keys
        .iter()
        .find(|k| k.address.as_deref() == Some("writer-2"))
        .unwrap();
    assert_eq!(writers.id.len(), 16);
    assert!(
        !writer_key.contains(&writers.id),
        "the id is not part of the key"
    );

    let writer = Client::new(&local.url, &writer_key);
    assert_eq!(code(writer.keys().await), "forbidden");
    assert_eq!(code(writer.revoke_key(&writers.id).await), "forbidden");
    writer.fetch("writer-2", None).await.unwrap();

    assert!(post.revoke_key(&writers.id).await.unwrap());
    assert!(
        !post.revoke_key(&writers.id).await.unwrap(),
        "already revoked"
    );
    assert_eq!(code(writer.fetch("writer-2", None).await), "unauthorized");
    let mcp = Mcp::new(&local, &writer_key);
    let refused = mcp
        .raw(json!({ "jsonrpc": "2.0", "id": 1, "method": "ping" }))
        .await;
    assert_eq!(refused.status().as_u16(), 401);
    let listed = post.keys().await.unwrap();
    assert!(
        listed
            .iter()
            .any(|k| k.id == writers.id && k.revoked_at.is_some())
    );
    assert_eq!(code(post.revoke_key("not-an-id").await), "invalid");

    // Another namespace's keys are not in the list, and cannot be revoked.
    local.store.create_namespace("other").await.unwrap();
    local.store.create_key("other", "t").await.unwrap();
    assert_eq!(post.keys().await.unwrap().len(), 2);
    let other_id = local.store.keys("other").await.unwrap()[0].id.clone();
    assert!(!post.revoke_key(&other_id).await.unwrap());
    scratch.remove().await;
}
