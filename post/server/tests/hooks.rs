//! The pre-delivery hook, signed wake webhooks, the wake stream, and labels
//! (M4, RFC 0004). An application is played by a small server in the test.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_post::hooks::{SIGNATURE_HEADER, verify};
use agent_post_client::{Client, Send};
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::post;
use common::{Local, Scratch};
use serde_json::{Map, Value, json};

/// What the application answers its hook with.
#[derive(Clone, Copy, PartialEq)]
enum Answer {
    Allow,
    /// Refuses anything sent to `writer-2`.
    RefuseWriter2,
    Broken,
}

/// A request the application received: its signature header and body.
type Received = (String, String);

#[derive(Clone)]
struct Application {
    answer: Arc<Mutex<Answer>>,
    hook_calls: Arc<Mutex<Vec<Received>>>,
    wakes: Arc<Mutex<Vec<Received>>>,
    /// How many wake posts to fail before taking one.
    fail_wakes: Arc<Mutex<u32>>,
    url: String,
}

impl Application {
    async fn start() -> Application {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let app = Application {
            answer: Arc::new(Mutex::new(Answer::Allow)),
            hook_calls: Arc::default(),
            wakes: Arc::default(),
            fail_wakes: Arc::default(),
            url: format!("http://{}", listener.local_addr().unwrap()),
        };
        let router = Router::new()
            .route("/hook", post(hook))
            .route("/wake", post(wake))
            .with_state(app.clone());
        tokio::spawn(async move { axum::serve(listener, router).await });
        app
    }
}

fn signature(headers: &HeaderMap) -> String {
    headers
        .get(SIGNATURE_HEADER)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string()
}

async fn hook(
    State(app): State<Application>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    app.hook_calls
        .lock()
        .unwrap()
        .push((signature(&headers), body.clone()));
    let request: Value = serde_json::from_str(&body).unwrap();
    match *app.answer.lock().unwrap() {
        Answer::Allow => (StatusCode::OK, json!({ "allow": true }).to_string()),
        Answer::RefuseWriter2 if request["message"]["recipient"] == "writer-2" => (
            StatusCode::OK,
            json!({ "allow": false, "reason": "writers take requests only from editors" })
                .to_string(),
        ),
        Answer::RefuseWriter2 => (StatusCode::OK, json!({ "allow": true }).to_string()),
        Answer::Broken => (StatusCode::INTERNAL_SERVER_ERROR, "oops".into()),
    }
}

async fn wake(State(app): State<Application>, headers: HeaderMap, body: String) -> StatusCode {
    let mut fail = app.fail_wakes.lock().unwrap();
    if *fail > 0 {
        *fail -= 1;
        return StatusCode::SERVICE_UNAVAILABLE;
    }
    app.wakes.lock().unwrap().push((signature(&headers), body));
    StatusCode::NO_CONTENT
}

async fn setup(scratch: &Scratch) -> (Local, Client) {
    let local = Local::start(scratch).await;
    let post = local.client();
    for a in ["planner-1", "writer-2", "editor-3"] {
        post.put_address(a).await.unwrap();
    }
    (local, post)
}

fn now() -> i64 {
    jiff::Timestamp::now().as_second()
}

async fn until<F: FnMut() -> bool>(what: &str, mut cond: F) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !cond() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Exit criterion: an application that registers a hook can refuse a
/// delivery, and the sender receives `refused_by_hook` with the
/// application's reason. Every call is signed.
#[tokio::test]
async fn the_hook_decides_each_delivery_and_its_calls_are_signed() {
    let scratch = Scratch::new("hook").await;
    let (_local, post) = setup(&scratch).await;
    let app = Application::start().await;
    let hooks = post
        .set_hooks(Some(&format!("{}/hook", app.url)), None)
        .await
        .unwrap();
    let secret = hooks
        .signing_secret
        .expect("a secret, made with the first URL");
    *app.answer.lock().unwrap() = Answer::RefuseWriter2;

    let refused = post
        .send(&Send::new(
            "k-1",
            "planner-1",
            "writer-2",
            "request",
            "notes?",
        ))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("refused_by_hook"));
    assert!(
        refused
            .to_string()
            .contains("writers take requests only from editors"),
        "{refused}"
    );
    assert!(
        post.inbox("writer-2", None, None).await.unwrap().is_empty(),
        "nothing stored"
    );

    let allowed = post
        .send(&Send::new(
            "k-2",
            "planner-1",
            "editor-3",
            "request",
            "notes?",
        ))
        .await
        .unwrap();
    assert!(!allowed.duplicate);
    let calls = app.hook_calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 2);
    let (signature, body) = &calls[1];
    assert!(
        verify(&secret, signature, body, now(), 300),
        "the call verifies with the namespace's secret"
    );
    assert!(!verify("whsec_wrong", signature, body, now(), 300));
    let request: Value = serde_json::from_str(body).unwrap();
    assert_eq!(request["type"], "delivery.check");
    assert_eq!(request["message"]["recipient"], "editor-3");
    assert_eq!(request["recipients"], json!(["editor-3"]));

    // A repeat of an accepted key returns the message without asking again.
    let again = post
        .send(&Send::new(
            "k-2",
            "planner-1",
            "editor-3",
            "request",
            "notes?",
        ))
        .await
        .unwrap();
    assert!(again.duplicate);
    assert_eq!(app.hook_calls.lock().unwrap().len(), 2);
    scratch.remove().await;
}

/// Exit criterion: with the hook unreachable, sends are refused with
/// `hook_unavailable`; so are answers that are not a clear yes or no.
#[tokio::test]
async fn an_unreachable_or_broken_hook_refuses_the_send() {
    let scratch = Scratch::new("hook-down").await;
    let (_local, post) = setup(&scratch).await;
    // A port nothing listens on.
    let closed = format!("http://127.0.0.1:{}/hook", common::free_port());
    post.set_hooks(Some(&closed), None).await.unwrap();
    let refused = post
        .send(&Send::new("k-1", "planner-1", "writer-2", "note", "x"))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("hook_unavailable"));

    let app = Application::start().await;
    *app.answer.lock().unwrap() = Answer::Broken;
    post.set_hooks(Some(&format!("{}/hook", app.url)), None)
        .await
        .unwrap();
    let refused = post
        .send(&Send::new("k-2", "planner-1", "writer-2", "note", "x"))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Some("hook_unavailable"));
    assert!(post.inbox("writer-2", None, None).await.unwrap().is_empty());

    post.set_hooks(None, None).await.unwrap();
    post.send(&Send::new("k-3", "planner-1", "writer-2", "note", "x"))
        .await
        .unwrap();
    scratch.remove().await;
}

/// Exit criterion: labels set on send are returned unchanged on read, with
/// the hook in the way too.
#[tokio::test]
async fn labels_come_back_unchanged() {
    let scratch = Scratch::new("labels").await;
    let (_local, post) = setup(&scratch).await;
    let app = Application::start().await;
    post.set_hooks(Some(&format!("{}/hook", app.url)), None)
        .await
        .unwrap();
    let mut labels = Map::new();
    labels.insert("origin".into(), json!("external"));
    labels.insert(
        "trust".into(),
        json!({ "level": 1, "checked": false, "by": ["hook", null] }),
    );
    post.send(&Send::new("k", "planner-1", "writer-2", "note", "x").labels(labels.clone()))
        .await
        .unwrap();
    let fetched = post.fetch("writer-2", None).await.unwrap();
    assert_eq!(fetched[0].message.labels.as_ref(), Some(&labels));
    let hook_saw: Value = serde_json::from_str(&app.hook_calls.lock().unwrap()[0].1).unwrap();
    assert_eq!(hook_saw["message"]["labels"], Value::Object(labels));
    scratch.remove().await;
}

/// Exit criterion: a wake webhook is signed, and a receiver can verify the
/// signature. One the application does not take is tried again.
#[tokio::test]
async fn wakes_are_posted_signed_and_tried_again() {
    let scratch = Scratch::new("webhook").await;
    let (_local, post) = setup(&scratch).await;
    let app = Application::start().await;
    *app.fail_wakes.lock().unwrap() = 1;
    let hooks = post
        .set_hooks(None, Some(&format!("{}/wake", app.url)))
        .await
        .unwrap();
    let secret = hooks.signing_secret.unwrap();
    let mut limits = post.limits().await.unwrap();
    limits.wake_window_ms = 100;
    post.set_limits(&limits).await.unwrap();

    for i in 0..3 {
        post.send(&Send::new(
            &format!("k-{i}"),
            "planner-1",
            "writer-2",
            "note",
            "x",
        ))
        .await
        .unwrap();
    }
    until("the wake to be taken, after one refusal", || {
        !app.wakes.lock().unwrap().is_empty()
    })
    .await;
    let (signature, body) = app.wakes.lock().unwrap()[0].clone();
    assert!(
        verify(&secret, &signature, &body, now(), 300),
        "the receiver can verify it"
    );
    let wake: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(wake["type"], "wake");
    assert_eq!(wake["wake"]["address"], "writer-2");
    assert_eq!(wake["wake"]["deliveries"], 3);
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        app.wakes.lock().unwrap().len(),
        1,
        "taken once, not posted again"
    );
    scratch.remove().await;
}

/// Wakes on the long-lived connection: each as it is emitted, and the ones
/// missed after reconnecting with Last-Event-ID.
#[tokio::test]
async fn the_wake_stream_sends_each_wake_and_catches_up() {
    let scratch = Scratch::new("stream").await;
    let (local, post) = setup(&scratch).await;
    let mut limits = post.limits().await.unwrap();
    limits.wake_window_ms = 100;
    post.set_limits(&limits).await.unwrap();

    let http = reqwest::Client::new();
    let mut stream = http
        .get(format!("{}/v1/wakes/stream", local.url))
        .bearer_auth(&local.key)
        .send()
        .await
        .unwrap();
    assert_eq!(stream.headers()["content-type"], "text/event-stream");
    post.send(&Send::new("k-1", "planner-1", "writer-2", "note", "x"))
        .await
        .unwrap();
    let first = next_event(&mut stream).await;
    assert_eq!(first["wake"]["address"], "writer-2");
    let first_id = first["wake"]["id"].as_i64().unwrap();
    drop(stream);

    // While disconnected, two more wakes.
    post.send(&Send::new("k-2", "planner-1", "editor-3", "note", "x"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    post.send(&Send::new("k-3", "planner-1", "writer-2", "note", "x"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    let mut stream = http
        .get(format!("{}/v1/wakes/stream", local.url))
        .bearer_auth(&local.key)
        .header("last-event-id", first_id.to_string())
        .send()
        .await
        .unwrap();
    let a = next_event(&mut stream).await;
    let b = next_event(&mut stream).await;
    assert_eq!(
        (a["wake"]["address"].as_str(), b["wake"]["address"].as_str()),
        (Some("editor-3"), Some("writer-2"))
    );
    assert!(a["wake"]["id"].as_i64().unwrap() > first_id);
    scratch.remove().await;
}

/// Reads the stream until the next `wake` event, and returns its data.
async fn next_event(stream: &mut reqwest::Response) -> Value {
    let mut buffer = String::new();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(end) = buffer.find("\n\n") {
            let event: String = buffer.drain(..end + 2).collect();
            if let Some(data) = event.lines().find_map(|l| l.strip_prefix("data: ")) {
                return serde_json::from_str(data).unwrap();
            }
            continue;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        let chunk = tokio::time::timeout(left, stream.chunk())
            .await
            .expect("an event in time")
            .unwrap()
            .expect("the stream stayed open");
        buffer.push_str(&String::from_utf8_lossy(&chunk));
    }
}
