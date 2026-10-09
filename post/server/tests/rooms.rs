//! Rooms (M6, RFC 0008): a team's notice board, read by members when they
//! choose, waking only the members a post tags.

mod common;

use std::time::Duration;

use agent_post_client::{Client, Error, Post};
use axum::Router;

use common::{Local, Scratch};
use serde_json::{Value, json};

fn code<T: std::fmt::Debug>(result: Result<T, Error>) -> String {
    result
        .unwrap_err()
        .code()
        .unwrap_or("transport")
        .to_string()
}

/// A room `team` with five members, and `outsider`, who is not one. Wakes
/// come quickly, so a test can count them.
async fn team(local: &Local) -> Client {
    let post = local.client();
    for a in ["a", "b", "c", "d", "e", "outsider"] {
        post.put_address(a).await.unwrap();
    }
    post.put_room("team", Some("the release team"))
        .await
        .unwrap();
    for a in ["a", "b", "c", "d", "e"] {
        post.add_room_member("team", a).await.unwrap();
    }
    let mut limits = post.limits().await.unwrap();
    limits.wake_window_ms = 100;
    post.set_limits(&limits).await.unwrap();
    post
}

/// Exit criterion: a post to a room of five, tagging one, creates exactly
/// one delivery and one wake; the other four get nothing pushed, and all
/// five can read the post in the room.
#[tokio::test]
async fn a_post_wakes_only_the_member_it_tags() {
    let scratch = Scratch::new("room-tag").await;
    let local = Local::start(&scratch).await;
    let post = team(&local).await;
    let sent = post
        .post(
            "team",
            &Post::new("p-1", "a", "The benchmark is in: 2.1x.").mention("b"),
        )
        .await
        .unwrap()
        .message;
    assert_eq!(sent.room.as_deref(), Some("team"));
    assert_eq!(sent.mentions, Some(vec!["b".to_string()]));

    let (_, deliveries) = post.message(&sent.id).await.unwrap();
    let to: Vec<&str> = deliveries.iter().map(|d| d.address.as_str()).collect();
    assert_eq!(to, ["b"], "one delivery, to the tagged member");
    for quiet in ["a", "c", "d", "e"] {
        assert!(
            post.inbox(quiet, None, None).await.unwrap().is_empty(),
            "{quiet} got mail"
        );
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let wakes = post.wakes(0, None).await.unwrap();
    assert_eq!(wakes.len(), 1);
    assert_eq!(wakes[0].address, "b");

    for member in ["a", "b", "c", "d", "e"] {
        let key = post.create_key(member).await.unwrap();
        let as_member = Client::new(&local.url, &key);
        let posts = as_member.posts("team", None, None).await.unwrap();
        assert_eq!(posts.len(), 1, "{member} reads the room");
        assert_eq!(posts[0].body, "The benchmark is in: 2.1x.");
    }
    let room = post.room("team").await.unwrap();
    assert_eq!((room.posts, room.topic.as_str()), (1, "the release team"));
    scratch.remove().await;
}

/// Exit criterion: a key for an address that is not a member gets
/// `not_found` for the room, its posts and its threads.
#[tokio::test]
async fn a_room_does_not_exist_for_an_outsider() {
    let scratch = Scratch::new("room-outsider").await;
    let local = Local::start(&scratch).await;
    let post = team(&local).await;
    let sent = post
        .post("team", &Post::new("p-1", "a", "team only").thread("t-team"))
        .await
        .unwrap()
        .message;
    let outsider = Client::new(&local.url, &post.create_key("outsider").await.unwrap());
    assert_eq!(code(outsider.room("team").await), "not_found");
    assert_eq!(code(outsider.posts("team", None, None).await), "not_found");
    assert_eq!(code(outsider.message(&sent.id).await), "not_found");
    assert_eq!(code(outsider.thread("t-team", None).await), "not_found");
    assert!(outsider.rooms(None).await.unwrap().is_empty());
    assert_eq!(
        code(
            outsider
                .post("team", &Post::new("p-2", "outsider", "let me in"))
                .await
        ),
        "not_found"
    );
    // A member's key sees it; the namespace key sees every room.
    let member = Client::new(&local.url, &post.create_key("c").await.unwrap());
    assert_eq!(member.rooms(None).await.unwrap().len(), 1);
    assert_eq!(member.thread("t-team", None).await.unwrap().len(), 1);
    scratch.remove().await;
}

/// Exit criterion: a member who joins reads the whole history; a member who
/// is removed can no longer read it.
#[tokio::test]
async fn joining_shows_the_history_and_leaving_hides_it() {
    let scratch = Scratch::new("room-history").await;
    let local = Local::start(&scratch).await;
    let post = team(&local).await;
    for i in 0..3 {
        post.post(
            "team",
            &Post::new(&format!("p-{i}"), "a", &format!("news {i}")),
        )
        .await
        .unwrap();
    }
    let late = Client::new(&local.url, &post.create_key("outsider").await.unwrap());
    assert_eq!(code(late.posts("team", None, None).await), "not_found");
    post.add_room_member("team", "outsider").await.unwrap();
    assert_eq!(
        late.posts("team", None, None).await.unwrap().len(),
        3,
        "the whole history"
    );
    post.remove_room_member("team", "outsider").await.unwrap();
    assert_eq!(code(late.posts("team", None, None).await), "not_found");
    scratch.remove().await;
}

/// Exit criterion: `room_read` returns only posts since the member's read
/// mark and moves it; asking again returns nothing new. The unread count
/// follows, and a member's own posts are not news to it.
#[tokio::test]
async fn room_read_returns_what_is_new_and_moves_the_mark() {
    let scratch = Scratch::new("room-read").await;
    let local = Local::start(&scratch).await;
    let post = team(&local).await;
    for i in 0..3 {
        post.post(
            "team",
            &Post::new(&format!("p-{i}"), "a", &format!("news {i}")),
        )
        .await
        .unwrap();
    }
    post.post("team", &Post::new("own", "b", "my own note"))
        .await
        .unwrap();
    let key = post.create_key("b").await.unwrap();
    let rooms = Client::new(&local.url, &key).rooms(None).await.unwrap();
    assert_eq!(rooms[0].unread, Some(3), "its own post is not unread");

    let call = |args: Value| {
        let (url, key) = (format!("{}/v1/mcp", local.url), key.clone());
        async move {
            let answer: Value = reqwest::Client::new()
                .post(url)
                .bearer_auth(key)
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": args }))
                .send()
                .await
                .unwrap()
                .json()
                .await
                .unwrap();
            answer["result"]["structuredContent"].clone()
        }
    };
    let first = call(json!({ "name": "room_read", "arguments": { "room": "team" } })).await;
    let bodies: Vec<&str> = first["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["body"].as_str().unwrap())
        .collect();
    assert_eq!(bodies, ["news 0", "news 1", "news 2"]);
    let again = call(json!({ "name": "room_read", "arguments": { "room": "team" } })).await;
    assert!(again["posts"].as_array().unwrap().is_empty(), "nothing new");
    let listed = call(json!({ "name": "room_list", "arguments": {} })).await;
    assert_eq!(listed["rooms"][0]["unread"], 0);

    post.post("team", &Post::new("p-3", "c", "news 3"))
        .await
        .unwrap();
    let newer = call(json!({ "name": "room_read", "arguments": { "room": "team" } })).await;
    assert_eq!(newer["posts"][0]["body"], "news 3");

    // Posting through MCP, as itself, tagging a member.
    let posted = call(json!({ "name": "room_post", "arguments": { "room": "team", "body": "seen it", "mentions": ["c"] } })).await;
    assert_eq!(posted["post"]["sender"], "b");
    assert_eq!(
        post.inbox("c", None, None).await.unwrap()[0].message.body,
        "seen it"
    );

    // A person marks a room read through the API, as their address: after
    // "news 2" come three posts by others.
    let all = post.posts("team", None, None).await.unwrap();
    assert_eq!(post.mark_read("team", "d", &all[2].id).await.unwrap(), 3);
    scratch.remove().await;
}

/// Exit criterion: tagging a non-member is refused; more tags than allowed
/// is refused; posting over the room's rate is `rate_limited`; a sender who
/// is not a member is refused; a repeated key makes one post.
#[tokio::test]
async fn tags_membership_and_rates_are_enforced() {
    let scratch = Scratch::new("room-limits").await;
    let local = Local::start(&scratch).await;
    let post = team(&local).await;
    assert_eq!(
        code(
            post.post("team", &Post::new("x-1", "a", "hi").mention("outsider"))
                .await
        ),
        "not_a_member"
    );
    assert_eq!(
        code(post.post("team", &Post::new("x-2", "outsider", "hi")).await),
        "not_a_member"
    );
    let mut limits = post.limits().await.unwrap();
    limits.mentions_per_post = 2;
    limits.room_per_minute = 3;
    post.set_limits(&limits).await.unwrap();
    let three = Post::new("x-3", "a", "hi")
        .mention("b")
        .mention("c")
        .mention("d");
    assert_eq!(code(post.post("team", &three).await), "invalid");
    let first = post
        .post("team", &Post::new("r-0", "a", "0"))
        .await
        .unwrap();
    let again = post
        .post("team", &Post::new("r-0", "a", "0 again"))
        .await
        .unwrap();
    assert!(again.duplicate);
    assert_eq!(again.message.id, first.message.id);
    post.post("team", &Post::new("r-1", "b", "1"))
        .await
        .unwrap();
    post.post("team", &Post::new("r-2", "c", "2"))
        .await
        .unwrap();
    assert_eq!(
        code(post.post("team", &Post::new("r-3", "d", "3")).await),
        "rate_limited"
    );
    assert_eq!(
        code(post.post("nowhere", &Post::new("r-4", "a", "?")).await),
        "not_found"
    );
    scratch.remove().await;
}

/// Exit criterion: two agents tagging each other in a thread are stopped at
/// the hop limit.
#[tokio::test]
async fn tagging_back_and_forth_stops_at_the_hop_limit() {
    let scratch = Scratch::new("room-hops").await;
    let local = Local::start(&scratch).await;
    let post = team(&local).await;
    let mut limits = post.limits().await.unwrap();
    limits.hop_limit = 4;
    post.set_limits(&limits).await.unwrap();
    let mut last = post
        .post("team", &Post::new("h-0", "a", "you?").mention("b"))
        .await
        .unwrap()
        .message;
    let mut accepted = 1;
    let refusal = loop {
        let (from, to) = if last.sender == "a" {
            ("b", "a")
        } else {
            ("a", "b")
        };
        let next = Post::new(&format!("h-{accepted}"), from, "no, you?")
            .mention(to)
            .in_reply_to(&last.id);
        match post.post("team", &next).await {
            Ok(sent) => {
                last = sent.message;
                accepted += 1;
            }
            Err(e) => break e,
        }
        assert!(accepted < 20, "never stopped");
    };
    assert_eq!(refusal.code(), Some("hop_limit_exceeded"));
    assert_eq!(accepted, 5, "hops 0 to 4");
    scratch.remove().await;
}

/// Exit criterion: the hook can refuse a post; it is asked with the room
/// and the tagged members.
#[tokio::test]
async fn the_hook_can_refuse_a_post() {
    let scratch = Scratch::new("room-hook").await;
    let local = Local::start(&scratch).await;
    let post = team(&local).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook_url = format!("http://{}/hook", listener.local_addr().unwrap());
    // Refuses any post that tags `e`, who is on leave.
    let router = Router::new().route(
        "/hook",
        axum::routing::post(|body: String| async move {
            let request: Value = serde_json::from_str(&body).unwrap();
            assert_eq!(request["type"], "room.post");
            assert_eq!(request["message"]["room"], "team");
            if request["recipients"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r == "e")
            {
                axum::Json(json!({ "allow": false, "reason": "e is on leave" }))
            } else {
                axum::Json(json!({ "allow": true }))
            }
        }),
    );
    tokio::spawn(async move { axum::serve(listener, router).await });
    post.set_hooks(Some(&hook_url), None).await.unwrap();
    let refused = post
        .post("team", &Post::new("k-1", "a", "ping").mention("e"))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("refused_by_hook"));
    assert!(refused.to_string().contains("e is on leave"));
    post.post("team", &Post::new("k-2", "a", "ping").mention("d"))
        .await
        .unwrap();
    assert_eq!(
        post.room("team").await.unwrap().posts,
        1,
        "only the allowed post is kept"
    );
    scratch.remove().await;
}
