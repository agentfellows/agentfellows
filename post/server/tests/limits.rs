//! Limits (M3, RFC 0003): the hop limit, rate limits, wake coalescing, and
//! limits per namespace.

mod common;

use std::time::Duration;

use agent_post_client::{Client, Error, Limits, Send};
use common::{Local, Scratch};
use serde_json::Value;

async fn pair(local: &Local) -> Client {
    let post = local.client();
    post.put_address("ping").await.unwrap();
    post.put_address("pong").await.unwrap();
    post
}

/// Exit criterion: two agents that always reply to each other are stopped at
/// the hop limit, and the refused send returns `hop_limit_exceeded`.
#[tokio::test]
async fn two_agents_replying_for_ever_stop_at_the_hop_limit() {
    let scratch = Scratch::new("hops").await;
    let local = Local::start(&scratch).await;
    let post = pair(&local).await;
    let limit = post.limits().await.unwrap().hop_limit;
    assert_eq!(limit, 20, "the default");

    let mut last = post
        .send(&Send::new("m-0", "ping", "pong", "chat", "hello"))
        .await
        .unwrap()
        .message;
    let mut accepted = 1;
    let refusal = loop {
        // Each always answers the other's last message.
        let (from, to) = (last.recipient.clone(), last.sender.clone());
        let reply = Send::new(&format!("m-{accepted}"), &from, &to, "chat", "and you?")
            .in_reply_to(&last.id);
        match post.send(&reply).await {
            Ok(sent) => {
                last = sent.message;
                accepted += 1;
            }
            Err(e) => break e,
        }
        assert!(accepted < 100, "never stopped");
    };
    assert_eq!(refusal.code(), Some("hop_limit_exceeded"));
    assert_eq!(
        last.hops, limit,
        "the last accepted message is at the limit"
    );
    assert_eq!(accepted, limit + 1, "hops 0 to the limit were accepted");
    scratch.remove().await;
}

/// Exit criterion: starting a new message in the same thread does not reset
/// the chain.
#[tokio::test]
async fn a_fresh_message_in_a_thread_continues_its_chain() {
    let scratch = Scratch::new("chain").await;
    let local = Local::start(&scratch).await;
    let post = pair(&local).await;
    let first = post
        .send(&Send::new("a", "ping", "pong", "chat", "1").thread("t"))
        .await
        .unwrap()
        .message;
    let reply = post
        .send(&Send::new("b", "pong", "ping", "chat", "2").in_reply_to(&first.id))
        .await
        .unwrap()
        .message;
    let fresh = post
        .send(&Send::new("c", "ping", "pong", "chat", "3").thread("t"))
        .await
        .unwrap()
        .message;
    assert_eq!((first.hops, reply.hops, fresh.hops), (0, 1, 2));
    let elsewhere = post
        .send(&Send::new("d", "ping", "pong", "chat", "4"))
        .await
        .unwrap()
        .message;
    assert_eq!(
        elsewhere.hops, 0,
        "a message with no thread starts its own chain"
    );

    let mut limits = post.limits().await.unwrap();
    limits.hop_limit = 2;
    post.set_limits(&limits).await.unwrap();
    let over = post
        .send(&Send::new("e", "pong", "ping", "chat", "5").thread("t"))
        .await;
    assert_eq!(over.unwrap_err().code(), Some("hop_limit_exceeded"));
    scratch.remove().await;
}

fn retry_after(e: &Error) -> u64 {
    match e {
        Error::Api {
            code,
            retry_after: Some(s),
            ..
        } if code == "rate_limited" => *s,
        other => panic!("expected rate_limited with retry_after, got {other:?}"),
    }
}

/// Exit criterion: a sender over its rate limit is refused with
/// `rate_limited` and told when it may retry. The same holds for a pair and
/// a thread; a repeated deduplication key is never refused.
#[tokio::test]
async fn senders_pairs_and_threads_over_their_rate_are_told_when_to_retry() {
    let scratch = Scratch::new("rates").await;
    let local = Local::start(&scratch).await;
    let post = pair(&local).await;
    post.put_address("third").await.unwrap();
    post.set_limits(&Limits {
        hop_limit: 1000,
        sender_per_minute: 5,
        pair_per_minute: 3,
        thread_per_minute: 4,
        wake_window_ms: 2000,
        room_per_minute: 60,
        mentions_per_post: 5,
    })
    .await
    .unwrap();

    // The pair: three from ping to pong, then refused; ping to third still goes.
    for i in 0..3 {
        post.send(&Send::new(&format!("p-{i}"), "ping", "pong", "chat", "x"))
            .await
            .unwrap();
    }
    let refused = post
        .send(&Send::new("p-3", "ping", "pong", "chat", "x"))
        .await
        .unwrap_err();
    let wait = retry_after(&refused);
    assert!((1..=60).contains(&wait), "retry after {wait}s");
    assert!(
        refused
            .to_string()
            .contains("this sender to this recipient"),
        "{refused}"
    );
    post.send(&Send::new("q-0", "ping", "third", "chat", "x"))
        .await
        .unwrap();
    post.send(&Send::new("q-1", "ping", "third", "chat", "x"))
        .await
        .unwrap();
    // The sender: that was five from ping.
    let refused = post
        .send(&Send::new("q-2", "ping", "third", "chat", "x"))
        .await
        .unwrap_err();
    assert!(
        refused.to_string().contains("from this sender"),
        "{refused}"
    );
    retry_after(&refused);
    // A retry of an accepted message is never refused.
    assert!(
        post.send(&Send::new("p-0", "ping", "pong", "chat", "x"))
            .await
            .unwrap()
            .duplicate
    );

    // The thread: four in one thread, from senders with room left.
    for (i, from) in ["pong", "third", "pong", "third"].iter().enumerate() {
        let to = if *from == "pong" { "third" } else { "pong" };
        post.send(&Send::new(&format!("t-{i}"), from, to, "chat", "x").thread("busy"))
            .await
            .unwrap();
    }
    let refused = post
        .send(&Send::new("t-4", "third", "pong", "chat", "x").thread("busy"))
        .await
        .unwrap_err();
    assert!(refused.to_string().contains("this thread"), "{refused}");

    // On the wire: 429 with Retry-After.
    let response = reqwest::Client::new()
        .post(format!("{}/v1/messages", local.url))
        .bearer_auth(&local.key)
        .json(&serde_json::json!({
            "dedup_key": "raw", "sender": "ping", "recipient": "pong", "kind": "chat", "body": "x"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status().as_u16(), 429);
    let header: u64 = response.headers()["retry-after"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    let body: Value = response.json().await.unwrap();
    assert_eq!(body["error"]["retry_after"], header);
    scratch.remove().await;
}

/// Exit criterion: ten deliveries to one address within the window produce
/// one wake.
#[tokio::test]
async fn ten_deliveries_within_the_window_make_one_wake() {
    let scratch = Scratch::new("wakes").await;
    let local = Local::start(&scratch).await;
    let post = pair(&local).await;
    let mut limits = post.limits().await.unwrap();
    limits.wake_window_ms = 3000;
    post.set_limits(&limits).await.unwrap();

    // Spread over 400ms or more: longer than the emitter's 50ms pass, well
    // inside the 3s window even on a slow machine.
    for i in 0..10 {
        post.send(&Send::new(&format!("w-{i}"), "ping", "pong", "chat", "x"))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    assert!(
        post.wakes(0, None).await.unwrap().is_empty(),
        "not before the window ends"
    );
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while post.wakes(0, None).await.unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "no wake emitted");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let wakes = post.wakes(0, None).await.unwrap();
    assert_eq!(wakes.len(), 1, "{wakes:?}");
    assert_eq!(
        (wakes[0].address.as_str(), wakes[0].deliveries),
        ("pong", 10)
    );
    let held = wakes[0]
        .emitted_at
        .parse::<jiff::Timestamp>()
        .unwrap()
        .duration_since(wakes[0].opened_at.parse::<jiff::Timestamp>().unwrap());
    assert!(
        held.as_millis() >= 3000,
        "emitted after {held:?}, inside the window"
    );

    // The next delivery opens a new wake, listed after the last one seen.
    post.send(&Send::new("w-10", "ping", "pong", "chat", "x"))
        .await
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while post.wakes(wakes[0].id, None).await.unwrap().is_empty() {
        assert!(std::time::Instant::now() < deadline, "no second wake");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let next = post.wakes(wakes[0].id, None).await.unwrap();
    assert_eq!(next.len(), 1);
    assert_eq!(next[0].deliveries, 1);
    scratch.remove().await;
}

/// Exit criterion: limits are configurable per namespace and have safe
/// defaults.
#[tokio::test]
async fn limits_belong_to_a_namespace_and_start_safe() {
    let scratch = Scratch::new("config").await;
    let local = Local::start(&scratch).await;
    let post = local.client();
    let defaults = post.limits().await.unwrap();
    assert_eq!(
        defaults,
        Limits {
            hop_limit: 20,
            sender_per_minute: 120,
            pair_per_minute: 30,
            thread_per_minute: 60,
            wake_window_ms: 2000,
            room_per_minute: 60,
            mentions_per_post: 5,
        }
    );
    let mut changed = defaults;
    changed.hop_limit = 5;
    assert_eq!(post.set_limits(&changed).await.unwrap(), changed);
    assert_eq!(post.limits().await.unwrap().hop_limit, 5);

    local.store.create_namespace("other").await.unwrap();
    let other = Client::new(
        &local.url,
        &local.store.create_key("other", "t").await.unwrap(),
    );
    assert_eq!(
        other.limits().await.unwrap(),
        defaults,
        "another namespace keeps its own"
    );

    let mut bad = defaults;
    bad.wake_window_ms = 10;
    assert_eq!(
        post.set_limits(&bad).await.unwrap_err().code(),
        Some("invalid")
    );
    bad = defaults;
    bad.sender_per_minute = 0;
    assert_eq!(
        post.set_limits(&bad).await.unwrap_err().code(),
        Some("invalid")
    );
    scratch.remove().await;
}
