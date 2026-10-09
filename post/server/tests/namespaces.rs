//! Namespaces and the Postgres store (M5, RFC 0006): isolation on every
//! route, usage per namespace, and two server processes on one database.

mod common;

use std::collections::HashSet;
use std::time::Duration;

use agent_post_client::{Client, Send, Usage};
use common::{Local, Process, Scratch, free_port, init};
use serde_json::json;

/// Exit criterion: a key for one namespace cannot read, list or address
/// anything in another. Every route is tried.
#[tokio::test]
async fn a_namespace_sees_nothing_of_another() {
    let scratch = Scratch::new("isolation").await;
    let local = Local::start(&scratch).await;
    let ours = local.client();
    for a in ["planner-1", "writer-2"] {
        ours.put_address(a).await.unwrap();
    }
    ours.put_channel("team").await.unwrap();
    ours.add_member("team", "writer-2").await.unwrap();
    let mut limits = ours.limits().await.unwrap();
    limits.wake_window_ms = 100;
    limits.hop_limit = 7;
    ours.set_limits(&limits).await.unwrap();
    let ours_hooks = ours
        .set_hooks(None, Some("http://127.0.0.1:9/wake"))
        .await
        .unwrap();
    let sent = ours
        .send(&Send::new("k-1", "planner-1", "team", "note", "ours").thread("t-1"))
        .await
        .unwrap()
        .message;
    let writer_key = ours.create_key("writer-2").await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(ours.wakes(0, None).await.unwrap().len(), 1);

    local.store.create_namespace("other").await.unwrap();
    let theirs = Client::new(
        &local.url,
        &local.store.create_key("other", "t").await.unwrap(),
    );
    let code = |e: agent_post_client::Error| e.code().unwrap_or("transport").to_string();

    assert!(theirs.addresses().await.unwrap().is_empty());
    assert!(theirs.channels().await.unwrap().is_empty());
    assert_eq!(code(theirs.channel("team").await.unwrap_err()), "not_found");
    assert_eq!(
        code(theirs.message(&sent.id).await.unwrap_err()),
        "not_found"
    );
    assert_eq!(
        code(theirs.thread("t-1", None).await.unwrap_err()),
        "not_found"
    );
    assert_eq!(
        code(theirs.inbox("writer-2", None, None).await.unwrap_err()),
        "not_found"
    );
    assert_eq!(
        code(theirs.fetch("writer-2", None).await.unwrap_err()),
        "not_found"
    );
    assert_eq!(
        code(theirs.add_member("team", "writer-2").await.unwrap_err()),
        "not_found"
    );
    assert!(theirs.wakes(0, None).await.unwrap().is_empty());
    assert_eq!(
        theirs.limits().await.unwrap().hop_limit,
        20,
        "its own limits"
    );
    let theirs_hooks = theirs.hooks().await.unwrap();
    assert_eq!(theirs_hooks.wake_url, None);
    assert_ne!(theirs_hooks.signing_secret, ours_hooks.signing_secret);
    assert_eq!(
        theirs.usage(None).await.unwrap(),
        Usage {
            messages: 0,
            deliveries: 0,
            wakes: 0
        }
    );

    // Their own addresses with our names are theirs alone.
    theirs.put_address("planner-1").await.unwrap();
    theirs.put_address("writer-2").await.unwrap();
    assert_eq!(
        code(
            theirs
                .send(&Send::new("x", "planner-1", "team", "note", "x"))
                .await
                .unwrap_err()
        ),
        "unknown_recipient"
    );
    let dedup = theirs
        .send(&Send::new("k-1", "planner-1", "writer-2", "note", "theirs"))
        .await
        .unwrap();
    assert!(!dedup.duplicate, "deduplication keys are per namespace");
    assert_eq!(
        theirs.ack("writer-2", &[sent.id.as_str()]).await.unwrap(),
        0
    );
    assert_eq!(
        code(theirs.create_key("ghost").await.unwrap_err()),
        "not_found"
    );

    // A key for one of our addresses is no key in theirs.
    let mcp = reqwest::Client::new()
        .post(format!("{}/v1/mcp", local.url))
        .bearer_auth(&writer_key)
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                       "params": { "name": "inbox_list", "arguments": {} } }))
        .send()
        .await
        .unwrap()
        .json::<serde_json::Value>()
        .await
        .unwrap();
    let ours_only = mcp["result"]["structuredContent"]["deliveries"]
        .as_array()
        .unwrap();
    assert_eq!(ours_only.len(), 1);
    assert_eq!(ours_only[0]["message"]["body"], "ours");

    assert_eq!(
        ours.inbox("writer-2", None, None).await.unwrap().len(),
        1,
        "ours untouched"
    );
    scratch.remove().await;
}

/// Exit criterion: sends, deliveries and wakes are counted per namespace and
/// can be read through the API.
#[tokio::test]
async fn usage_is_counted_per_namespace() {
    let scratch = Scratch::new("usage").await;
    let local = Local::start(&scratch).await;
    let post = local.client();
    for a in ["lead", "a", "b", "c"] {
        post.put_address(a).await.unwrap();
    }
    post.put_channel("team").await.unwrap();
    for m in ["a", "b", "c"] {
        post.add_member("team", m).await.unwrap();
    }
    let mut limits = post.limits().await.unwrap();
    limits.wake_window_ms = 100;
    post.set_limits(&limits).await.unwrap();
    post.send(&Send::new("1", "lead", "team", "note", "x"))
        .await
        .unwrap();
    post.send(&Send::new("2", "lead", "a", "note", "x"))
        .await
        .unwrap();
    post.send(&Send::new("2", "lead", "a", "note", "x"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    // Two messages (the repeat is not one), four deliveries, three wakes
    // (a, b and c; a's two deliveries share one).
    assert_eq!(
        post.usage(None).await.unwrap(),
        Usage {
            messages: 2,
            deliveries: 4,
            wakes: 3
        }
    );
    let later = post.usage(Some("2999-01-01T00:00:00Z")).await.unwrap();
    assert_eq!(
        later,
        Usage {
            messages: 0,
            deliveries: 0,
            wakes: 0
        }
    );
    scratch.remove().await;
}

/// Exit criterion: two server processes on one Postgres database deliver
/// every message exactly once to each inbox, with the same keys sent to
/// both at once. On SQLite (one process by design) it only says so.
#[tokio::test]
async fn two_servers_on_one_database_deliver_each_message_once() {
    let scratch = Scratch::new("two-servers").await;
    if !scratch.is_postgres() {
        eprintln!(
            "skipped: needs AGENT_POST_TEST_POSTGRES (several processes share Postgres, not SQLite)"
        );
        scratch.remove().await;
        return;
    }
    let key = init(&scratch.db());
    let a = Process::serve(&scratch.db(), free_port()).await;
    let b = Process::serve(&scratch.db(), free_port()).await;
    let (on_a, on_b) = (Client::new(&a.url, &key), Client::new(&b.url, &key));
    on_a.put_address("lead").await.unwrap();
    on_a.put_channel("team").await.unwrap();
    for i in 0..5 {
        let m = format!("member-{i}");
        on_b.put_address(&m).await.unwrap();
        on_b.add_member("team", &m).await.unwrap();
    }
    let mut limits = on_a.limits().await.unwrap();
    limits.sender_per_minute = 10_000;
    limits.pair_per_minute = 10_000;
    limits.thread_per_minute = 10_000;
    limits.hop_limit = 10_000;
    on_a.set_limits(&limits).await.unwrap();

    // Sixty messages, each sent to both servers at the same moment.
    let mut tasks = Vec::new();
    for i in 0..60 {
        for server in [on_a.clone(), on_b.clone()] {
            tasks.push(tokio::spawn(async move {
                server
                    .send(&Send::new(
                        &format!("k-{i}"),
                        "lead",
                        "team",
                        "note",
                        &format!("{i}"),
                    ))
                    .await
                    .unwrap()
            }));
        }
    }
    let mut ids = HashSet::new();
    let mut duplicates = 0;
    for t in tasks {
        let sent = t.await.unwrap();
        ids.insert(sent.message.id);
        duplicates += sent.duplicate as usize;
    }
    assert_eq!(ids.len(), 60, "one message per key");
    assert_eq!(
        duplicates, 60,
        "each second send was told it repeated the first"
    );
    for i in 0..5 {
        let inbox = on_a
            .inbox(&format!("member-{i}"), None, Some(500))
            .await
            .unwrap();
        let seen: HashSet<String> = inbox.iter().map(|d| d.message.id.clone()).collect();
        assert_eq!(inbox.len(), 60, "member-{i}: each message once");
        assert_eq!(seen, ids);
    }
    tokio::time::sleep(Duration::from_millis(2500)).await;
    let usage = on_b.usage(None).await.unwrap();
    assert_eq!((usage.messages, usage.deliveries), (60, 300));
    let wakes = on_a.wakes(0, Some(500)).await.unwrap();
    let covered: i64 = wakes.iter().map(|w| w.deliveries).sum();
    assert_eq!(covered, 300, "every delivery in exactly one emitted wake");
    drop((a, b));
    scratch.remove().await;
}
