//! Channels and threads (M2): fan-out to one delivery per member, and a
//! conversation kept in order.

mod common;

use agent_post_client::{Client, Error, Send};
use common::{Local, Scratch};

fn code<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    match result {
        Err(e) => e.code().unwrap_or("transport").to_string(),
        Ok(v) => panic!("expected an error, got {v:?}"),
    }
}

/// A channel `team` of `n` members (`member-0` ...), and `lead`, who is not one.
async fn team(post: &Client, n: usize) -> Vec<String> {
    post.put_address("lead").await.unwrap();
    post.put_channel("team").await.unwrap();
    let mut members = Vec::new();
    for i in 0..n {
        let a = format!("member-{i}");
        post.put_address(&a).await.unwrap();
        assert!(post.add_member("team", &a).await.unwrap());
        members.push(a);
    }
    members
}

/// Exit criterion: a message to a channel of ten members creates exactly
/// ten deliveries, under concurrent sends.
#[tokio::test]
async fn a_channel_of_ten_gets_ten_deliveries_per_message_under_concurrent_sends() {
    let scratch = Scratch::new("fanout").await;
    let local = Local::start(&scratch).await;
    let post = local.client();
    let members = team(&post, 10).await;

    let sends = (0..30).map(|i| {
        let post = post.clone();
        tokio::spawn(async move {
            post.send(&Send::new(
                &format!("k-{i}"),
                "lead",
                "team",
                "update",
                &format!("update {i}"),
            ))
            .await
            .unwrap()
            .message
        })
    });
    let mut sent = Vec::new();
    for task in sends {
        sent.push(task.await.unwrap());
    }
    for message in &sent {
        assert!(message.to_channel);
        let (_, deliveries) = post.message(&message.id).await.unwrap();
        assert_eq!(deliveries.len(), 10, "{}", message.id);
    }
    for member in &members {
        assert_eq!(
            post.inbox(member, None, Some(500)).await.unwrap().len(),
            30,
            "{member}"
        );
    }
    scratch.remove().await;
}

/// Exit criterion: a member added after a message was sent does not receive
/// it. A member removed keeps what it already has.
#[tokio::test]
async fn membership_counts_at_the_moment_of_sending() {
    let scratch = Scratch::new("membership").await;
    let local = Local::start(&scratch).await;
    let post = local.client();
    team(&post, 2).await;
    post.send(&Send::new("before", "lead", "team", "note", "before"))
        .await
        .unwrap();
    post.put_address("late").await.unwrap();
    post.add_member("team", "late").await.unwrap();
    assert!(post.remove_member("team", "member-1").await.unwrap());
    post.send(&Send::new("after", "lead", "team", "note", "after"))
        .await
        .unwrap();

    let bodies = |list: Vec<agent_post_client::Delivery>| {
        list.into_iter().map(|d| d.message.body).collect::<Vec<_>>()
    };
    assert_eq!(
        bodies(post.inbox("late", None, None).await.unwrap()),
        ["after"]
    );
    assert_eq!(
        bodies(post.inbox("member-1", None, None).await.unwrap()),
        ["before"]
    );
    assert_eq!(
        bodies(post.inbox("member-0", None, None).await.unwrap()),
        ["before", "after"]
    );
    let channel = post.channel("team").await.unwrap();
    assert_eq!(channel.members, ["late", "member-0"]);
    scratch.remove().await;
}

/// Exit criterion: each member's delivery state is independent of the
/// others'.
#[tokio::test]
async fn each_members_delivery_has_its_own_state() {
    let scratch = Scratch::new("independent").await;
    let local = Local::start(&scratch).await;
    let post = local.client();
    team(&post, 3).await;
    let id = post
        .send(&Send::new("k", "lead", "team", "note", "x"))
        .await
        .unwrap()
        .message
        .id;
    post.fetch("member-0", None).await.unwrap();
    post.fetch("member-1", None).await.unwrap();
    post.ack("member-1", &[id.as_str()]).await.unwrap();
    let (_, deliveries) = post.message(&id).await.unwrap();
    let states: Vec<(&str, &str)> = deliveries
        .iter()
        .map(|d| (d.address.as_str(), d.state.as_str()))
        .collect();
    assert_eq!(
        states,
        [
            ("member-0", "read"),
            ("member-1", "acknowledged"),
            ("member-2", "delivered")
        ]
    );
    scratch.remove().await;
}

/// Exit criterion: messages in one thread are returned in the order they
/// were accepted, under concurrent sends, both from the thread and in each
/// recipient's inbox.
#[tokio::test]
async fn a_thread_keeps_the_order_messages_were_accepted_in() {
    let scratch = Scratch::new("threads").await;
    let local = Local::start(&scratch).await;
    let post = local.client();
    team(&post, 3).await;
    // Forty messages in one thread are a chain of forty hops (RFC 0003):
    // over the default limit of 20. This test is about order, so raise it.
    let mut limits = post.limits().await.unwrap();
    limits.hop_limit = 100;
    post.set_limits(&limits).await.unwrap();
    let sends = (0..40).map(|i| {
        let post = post.clone();
        // From each member in turn, to the whole channel, in one thread.
        let from = format!("member-{}", i % 3);
        tokio::spawn(async move {
            post.send(
                &Send::new(&format!("k-{i}"), &from, "team", "note", &format!("{i}"))
                    .thread("release-0.5"),
            )
            .await
            .unwrap()
        })
    });
    for task in sends {
        task.await.unwrap();
    }
    let thread = post.thread("release-0.5", Some(500)).await.unwrap();
    assert_eq!(thread.len(), 40);
    let accepted: Vec<&str> = thread.iter().map(|m| m.accepted_at.as_str()).collect();
    let mut sorted = accepted.clone();
    sorted.sort();
    assert_eq!(accepted, sorted, "accepted times never go back");

    let thread_ids: Vec<String> = thread.iter().map(|m| m.id.clone()).collect();
    for member in ["member-0", "member-1", "member-2"] {
        let inbox: Vec<String> = post
            .fetch(member, Some(500))
            .await
            .unwrap()
            .into_iter()
            .map(|d| d.message.id)
            .collect();
        let expected: Vec<String> = thread
            .iter()
            .filter(|m| m.sender != member)
            .map(|m| m.id.clone())
            .collect();
        assert_eq!(
            inbox, expected,
            "{member}: the thread's order, without its own messages"
        );
        assert!(inbox.iter().all(|id| thread_ids.contains(id)));
    }
    assert_eq!(code(post.thread("no-such-thread", None).await), "not_found");
    scratch.remove().await;
}

/// Addresses and channels share names, so a recipient is never ambiguous,
/// and the sender of a channel message does not get it back.
#[tokio::test]
async fn names_are_shared_and_a_sender_does_not_mail_itself() {
    let scratch = Scratch::new("names").await;
    let local = Local::start(&scratch).await;
    let post = local.client();
    team(&post, 2).await;
    assert_eq!(code(post.put_address("team").await), "name_taken");
    assert_eq!(code(post.put_channel("lead").await), "name_taken");
    assert!(
        !post.put_channel("team").await.unwrap(),
        "creating it again is harmless"
    );

    let sent = post
        .send(&Send::new("k", "member-0", "team", "note", "hi all"))
        .await
        .unwrap();
    let (_, deliveries) = post.message(&sent.message.id).await.unwrap();
    let to: Vec<&str> = deliveries.iter().map(|d| d.address.as_str()).collect();
    assert_eq!(to, ["member-1"], "not back to member-0");

    assert_eq!(code(post.add_member("team", "nobody").await), "not_found");
    assert_eq!(code(post.add_member("nowhere", "lead").await), "not_found");
    assert_eq!(
        code(
            post.send(&Send::new("k2", "lead", "nowhere", "note", "x"))
                .await
        ),
        "unknown_recipient"
    );
    assert_eq!(
        code(
            post.send(&Send::new("k3", "team", "lead", "note", "x"))
                .await
        ),
        "unknown_sender",
        "a channel cannot send"
    );
    assert_eq!(post.channels().await.unwrap().len(), 1);
    scratch.remove().await;
}
