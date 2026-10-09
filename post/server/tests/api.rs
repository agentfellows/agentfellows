//! The API of M1, through the Rust SDK: addresses, send, read, acknowledge,
//! and the refusals (RFC 0002).

mod common;

use agent_post_client::{Client, Error, Send};
use common::{Local, Scratch};
use serde_json::{Map, Value, json};

async fn with_addresses(local: &Local, addresses: &[&str]) -> Client {
    let post = local.client();
    for a in addresses {
        post.put_address(a).await.unwrap();
    }
    post
}

fn code(result: Result<impl std::fmt::Debug, Error>) -> String {
    match result {
        Err(e) => e.code().unwrap_or("transport").to_string(),
        Ok(v) => panic!("expected an error, got {v:?}"),
    }
}

/// Exit criterion: a message sent through the API appears in the
/// recipient's inbox and moves through delivered, read and acknowledged.
#[tokio::test]
async fn a_message_moves_through_delivered_read_and_acknowledged() {
    let scratch = Scratch::new("states").await;
    let local = Local::start(&scratch).await;
    let post = with_addresses(&local, &["planner-1", "writer-2"]).await;

    let sent = post
        .send(&Send::new(
            "notes-0.5",
            "planner-1",
            "writer-2",
            "request",
            "Draft the release notes.",
        ))
        .await
        .unwrap();
    assert!(!sent.duplicate);
    assert!(sent.message.id.starts_with("msg_") && sent.message.thread.starts_with("th_"));
    assert_eq!(sent.message.hops, 0);

    let listed = post.inbox("writer-2", None, None).await.unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].state, "delivered");
    assert_eq!(
        post.inbox("writer-2", None, None).await.unwrap()[0].state,
        "delivered",
        "listing changes nothing"
    );

    let fetched = post.fetch("writer-2", None).await.unwrap();
    assert_eq!(fetched.len(), 1);
    assert_eq!(fetched[0].state, "read");
    assert_eq!(fetched[0].message, sent.message);
    assert!(fetched[0].read_at.is_some());
    assert!(
        post.fetch("writer-2", None).await.unwrap().is_empty(),
        "fetched mail is not fetched again"
    );

    assert_eq!(
        post.ack("writer-2", &[sent.message.id.as_str()])
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        post.ack("writer-2", &[sent.message.id.as_str()])
            .await
            .unwrap(),
        0,
        "a repeat is harmless"
    );
    let (_, deliveries) = post.message(&sent.message.id).await.unwrap();
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].address, "writer-2");
    assert_eq!(deliveries[0].state, "acknowledged");
    assert!(deliveries[0].acknowledged_at.is_some());

    let addresses = post.addresses().await.unwrap();
    let writer = addresses.iter().find(|a| a.address == "writer-2").unwrap();
    assert_eq!((writer.unread, writer.unacknowledged), (0, 0));
    scratch.remove().await;
}

/// Exit criterion: two sends with the same deduplication key create one message.
#[tokio::test]
async fn the_same_deduplication_key_makes_one_message() {
    let scratch = Scratch::new("dedup").await;
    let local = Local::start(&scratch).await;
    let post = with_addresses(&local, &["planner-1", "writer-2"]).await;
    let first = post
        .send(&Send::new("k-1", "planner-1", "writer-2", "note", "first"))
        .await
        .unwrap();
    let again = post
        .send(&Send::new(
            "k-1",
            "planner-1",
            "writer-2",
            "note",
            "a retry, worded differently",
        ))
        .await
        .unwrap();
    assert!(again.duplicate);
    assert_eq!(
        again.message, first.message,
        "the first message is returned"
    );
    assert_eq!(post.inbox("writer-2", None, None).await.unwrap().len(), 1);
    scratch.remove().await;
}

/// Exit criterion: a send to an unknown address is refused with a reason code.
#[tokio::test]
async fn unknown_addresses_and_replies_are_refused_with_a_code() {
    let scratch = Scratch::new("unknown").await;
    let local = Local::start(&scratch).await;
    let post = with_addresses(&local, &["planner-1"]).await;
    let to_nobody = Send::new("k-1", "planner-1", "writer-9", "note", "hello");
    assert_eq!(code(post.send(&to_nobody).await), "unknown_recipient");
    let from_nobody = Send::new("k-2", "ghost", "planner-1", "note", "hello");
    assert_eq!(code(post.send(&from_nobody).await), "unknown_sender");
    let bad_reply =
        Send::new("k-3", "planner-1", "planner-1", "note", "re").in_reply_to("msg_none");
    assert_eq!(code(post.send(&bad_reply).await), "unknown_reply");
    assert_eq!(code(post.fetch("writer-9", None).await), "not_found");
    assert_eq!(code(post.message("msg_none").await), "not_found");
    assert!(
        post.inbox("planner-1", None, None)
            .await
            .unwrap()
            .is_empty(),
        "nothing stored"
    );
    scratch.remove().await;
}

/// Exit criterion: a request without a valid namespace key is refused.
#[tokio::test]
async fn a_request_without_a_valid_key_is_refused() {
    let scratch = Scratch::new("auth").await;
    let local = Local::start(&scratch).await;
    for key in ["", "ap_not-a-key"] {
        let post = Client::new(&local.url, key);
        assert_eq!(code(post.addresses().await), "unauthorized");
        assert_eq!(code(post.put_address("writer-2").await), "unauthorized");
    }
    Client::new(&local.url, "").health().await.unwrap();
    scratch.remove().await;
}

/// A key for one namespace sees nothing of another, and cannot address it.
#[tokio::test]
async fn namespaces_do_not_see_each_other() {
    let scratch = Scratch::new("namespaces").await;
    let local = Local::start(&scratch).await;
    let ours = with_addresses(&local, &["planner-1", "writer-2"]).await;
    let sent = ours
        .send(&Send::new("k-1", "planner-1", "writer-2", "note", "secret"))
        .await
        .unwrap();

    local.store.create_namespace("other").await.unwrap();
    let other_key = local.store.create_key("other", "test").await.unwrap();
    let theirs = Client::new(&local.url, &other_key);
    assert!(theirs.addresses().await.unwrap().is_empty());
    assert_eq!(code(theirs.message(&sent.message.id).await), "not_found");
    assert_eq!(
        code(theirs.inbox("writer-2", None, None).await),
        "not_found"
    );
    assert_eq!(code(theirs.fetch("writer-2", None).await), "not_found");
    theirs.put_address("writer-2").await.unwrap();
    assert!(
        theirs.fetch("writer-2", None).await.unwrap().is_empty(),
        "their writer-2 is not ours"
    );
    assert_eq!(
        theirs
            .ack("writer-2", &[sent.message.id.as_str()])
            .await
            .unwrap(),
        0
    );
    assert_eq!(
        code(
            theirs
                .send(&Send::new("k-1", "writer-2", "planner-1", "note", "hi"))
                .await
        ),
        "unknown_recipient"
    );
    let dedup_elsewhere = theirs
        .send(&Send::new("k-1", "writer-2", "writer-2", "note", "mine"))
        .await
        .unwrap();
    assert!(
        !dedup_elsewhere.duplicate,
        "deduplication keys are per namespace"
    );
    assert_eq!(
        ours.inbox("writer-2", Some("delivered"), None)
            .await
            .unwrap()
            .len(),
        1,
        "ours untouched"
    );
    scratch.remove().await;
}

/// A reply joins its original's thread and is one hop further along.
#[tokio::test]
async fn a_reply_joins_the_thread_one_hop_further() {
    let scratch = Scratch::new("replies").await;
    let local = Local::start(&scratch).await;
    let post = with_addresses(&local, &["planner-1", "writer-2"]).await;
    let ask = post
        .send(&Send::new(
            "k-1",
            "planner-1",
            "writer-2",
            "request",
            "notes?",
        ))
        .await
        .unwrap()
        .message;
    let answer = post
        .send(&Send::new("k-2", "writer-2", "planner-1", "reply", "done").in_reply_to(&ask.id))
        .await
        .unwrap()
        .message;
    assert_eq!(answer.thread, ask.thread);
    assert_eq!(answer.hops, 1);
    assert_eq!(answer.in_reply_to.as_deref(), Some(ask.id.as_str()));
    let own = post
        .send(&Send::new("k-3", "planner-1", "writer-2", "note", "x").thread("release-0.5"))
        .await
        .unwrap();
    assert_eq!(own.message.thread, "release-0.5");
    scratch.remove().await;
}

/// Labels come back as they were sent; malformed requests are refused as
/// `invalid`, with the API's error body.
#[tokio::test]
async fn labels_round_trip_and_bad_requests_are_invalid() {
    let scratch = Scratch::new("invalid").await;
    let local = Local::start(&scratch).await;
    let post = with_addresses(&local, &["planner-1", "writer-2"]).await;
    let mut labels = Map::new();
    labels.insert("origin".into(), json!("internal"));
    labels.insert("nested".into(), json!({ "n": [1, 2.5, "three"] }));
    let sent = post
        .send(&Send::new("k-1", "planner-1", "writer-2", "note", "x").labels(labels.clone()))
        .await
        .unwrap();
    assert_eq!(
        post.fetch("writer-2", None).await.unwrap()[0]
            .message
            .labels,
        Some(labels)
    );
    assert_eq!(sent.message.labels.unwrap()["origin"], json!("internal"));

    assert_eq!(code(post.put_address("has space").await), "invalid");
    assert!(post.put_address("repo:acme.api_v2-x").await.unwrap());
    scratch.remove().await;
}

/// Raw requests: unknown fields, a bad state, a body too long, an unknown route.
#[tokio::test]
async fn raw_requests_get_the_api_error_body() {
    let scratch = Scratch::new("raw").await;
    let local = Local::start(&scratch).await;
    with_addresses(&local, &["planner-1", "writer-2"]).await;
    let http = reqwest::Client::new();
    let call = |method: reqwest::Method, path: &str, body: Option<Value>| {
        let mut r = http
            .request(method, format!("{}{path}", local.url))
            .bearer_auth(&local.key);
        if let Some(b) = body {
            r = r.json(&b);
        }
        r
    };
    let cases = [
        (
            call(
                reqwest::Method::POST,
                "/v1/messages",
                Some(json!({
                    "dedup_key": "k", "sender": "planner-1", "recipient": "writer-2", "kind": "note", "body": "x", "priority": 1
                })),
            ),
            400,
            "invalid",
        ),
        (
            call(
                reqwest::Method::POST,
                "/v1/messages",
                Some(json!({
                    "dedup_key": "k", "sender": "planner-1", "recipient": "writer-2", "kind": "note", "body": "x".repeat(64 * 1024 + 1)
                })),
            ),
            400,
            "invalid",
        ),
        (
            call(
                reqwest::Method::GET,
                "/v1/addresses/writer-2/inbox?state=lost",
                None,
            ),
            400,
            "invalid",
        ),
        (
            call(
                reqwest::Method::GET,
                "/v1/addresses/writer-2/inbox?limit=0",
                None,
            ),
            400,
            "invalid",
        ),
        (
            call(reqwest::Method::PUT, "/v1/addresses/has%20space", None),
            400,
            "invalid",
        ),
        (
            call(reqwest::Method::GET, "/v1/nothing-here", None),
            404,
            "not_found",
        ),
    ];
    for (request, status, expected) in cases {
        let response = request.send().await.unwrap();
        assert_eq!(response.status().as_u16(), status);
        let body: Value = response.json().await.unwrap();
        assert_eq!(body["error"]["code"], expected, "{body}");
        assert!(
            body["error"]["message"]
                .as_str()
                .is_some_and(|m| !m.is_empty())
        );
    }
    scratch.remove().await;
}

/// Paths outside /v1 are the console's (RFC 0007): its page, with a policy
/// that keeps scripts to the console's own, whether or not it is built.
#[tokio::test]
async fn the_console_is_served_outside_the_api() {
    let scratch = Scratch::new("console").await;
    let local = Local::start(&scratch).await;
    for path in ["/", "/inbox/writer-2", "/settings"] {
        let response = reqwest::get(format!("{}{path}", local.url)).await.unwrap();
        assert_eq!(response.status().as_u16(), 200, "{path}");
        assert!(
            response.headers()["content-type"]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        let policy = response.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .to_string();
        assert!(policy.starts_with("default-src 'self'"), "{policy}");
        assert!(response.text().await.unwrap().contains("agent-post"));
    }
    let api = reqwest::get(format!("{}/v1/no-such-route", local.url))
        .await
        .unwrap();
    assert_eq!(api.status().as_u16(), 404);
    let body: Value = api.json().await.unwrap();
    assert_eq!(
        body["error"]["code"], "not_found",
        "the API's own 404, not the console"
    );
    scratch.remove().await;
}
