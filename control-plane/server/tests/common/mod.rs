//! A stand-in for an agent-workspace service: it takes a session, writes
//! the events a real one would, and ends it. What it does depends on the
//! task: "spend" replies until the budget is gone, "hang" waits to be
//! revoked, "please-crash" replies once and fails, "overrun" replies once
//! and runs out of time, "linger" replies once and completes three seconds
//! later, and anything else replies once and completes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

/// The key the fake accepts.
pub const KEY: &str = "fake-aw-key";

/// What one reply costs.
pub const COST: f64 = 0.25;

#[derive(Default)]
struct Session {
    events: Vec<Value>,
    outcome: String,
    revoked: bool,
}

#[derive(Default)]
struct Inner {
    sessions: HashMap<String, Session>,
    /// Each session's manifest, as it was sent.
    manifests: HashMap<String, Value>,
    /// Each session's prompt, as it was sent.
    prompts: HashMap<String, String>,
    /// Session ids by idempotency key.
    keys: HashMap<String, String>,
    created: usize,
    revokes: usize,
    /// A key it takes beside [`KEY`], as a pool host's own (RFC 0062).
    also: Option<String>,
}

#[derive(Clone, Default)]
pub struct Fake {
    inner: Arc<Mutex<Inner>>,
    pub url: String,
    /// Its server, to stop it as a sandbox host that goes away (RFC 0062).
    serving: Arc<Mutex<Option<tokio::task::AbortHandle>>>,
}

impl Fake {
    pub async fn start() -> Fake {
        let mut fake = Fake::default();
        let app = Router::new()
            .route("/v1/sessions", post(create))
            .route("/v1/sessions/{id}", get(session))
            .route("/v1/sessions/{id}/events", get(events))
            .route("/v1/sessions/{id}/output", get(output))
            .route("/v1/sessions/{id}/revoke", post(revoke))
            .route("/v1/health", get(|| async { Json(json!({ "ok": true })) }))
            .with_state(fake.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        fake.url = format!("http://{}", listener.local_addr().unwrap());
        let serving = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        *fake.serving.lock().unwrap() = Some(serving.abort_handle());
        fake
    }

    /// Takes `key` too, beside the one every test uses. Each test binary
    /// uses some of these helpers and not others.
    #[allow(dead_code)]
    pub fn also_accept(&self, key: &str) {
        self.inner.lock().unwrap().also = Some(key.to_string());
    }

    /// Stops answering, as a sandbox host that went away: its address
    /// refuses every request from now on.
    #[allow(dead_code)]
    pub fn stop(&self) {
        if let Some(serving) = self.serving.lock().unwrap().take() {
            serving.abort();
        }
    }

    /// Sessions started, a repeated start with the same key not counted.
    pub fn created(&self) -> usize {
        self.inner.lock().unwrap().created
    }

    /// The manifest a session was started with.
    pub fn manifest(&self, id: &str) -> Value {
        self.inner.lock().unwrap().manifests[id].clone()
    }

    /// The prompt a session was started with.
    pub fn prompt(&self, id: &str) -> String {
        self.inner.lock().unwrap().prompts[id].clone()
    }

    pub fn revokes(&self) -> usize {
        self.inner.lock().unwrap().revokes
    }

    fn add(&self, id: &str, kind: &str, data: Value) {
        let mut inner = self.inner.lock().unwrap();
        let s = inner.sessions.get_mut(id).unwrap();
        let seq = s.events.len() as i64 + 1;
        s.events.push(json!({
            "seq": seq, "time": chrono_now(), "session_id": id, "source": "gateway",
            "type": kind, "data": data,
        }));
    }

    fn end(&self, id: &str, outcome: &str) {
        self.add(id, "session.ended", json!({ "outcome": outcome }));
        self.inner
            .lock()
            .unwrap()
            .sessions
            .get_mut(id)
            .unwrap()
            .outcome = outcome.into();
    }

    fn reply(&self, id: &str) {
        self.add(
            id,
            "budget.consumed",
            json!({ "model": "qwen2.5:7b", "cost_usd": COST,
                    "usage": { "input_tokens": 1000, "output_tokens": 50, "cache_read_input_tokens": 200 } }),
        );
    }
}

fn chrono_now() -> String {
    // RFC 3339 in UTC, as the service writes it.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let secs = now.as_secs() as i64;
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (y, m, d) = civil(days);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

/// Days since 1970-01-01 as a date (Howard Hinnant's algorithm).
fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn authorised(fake: &Fake, headers: &HeaderMap) -> bool {
    let also = fake.inner.lock().unwrap().also.clone();
    if let Some(also) = also
        && headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v == format!("Bearer {also}"))
    {
        return true;
    }
    authorised_by_key(headers)
}

fn authorised_by_key(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == format!("Bearer {KEY}"))
}

fn session_json(id: &str, outcome: &str) -> Value {
    json!({
        "id": id, "status": if outcome.is_empty() { "running" } else { "ended" },
        "outcome": outcome, "totals": { "requests": 0, "tokens": 0, "cost_usd": 0.0 },
    })
}

async fn create(State(fake): State<Fake>, headers: HeaderMap, Json(req): Json<Value>) -> Response {
    if !authorised(&fake, &headers) {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": { "code": "unauthenticated", "message": "no" } })),
        )
            .into_response();
    }
    let key = headers
        .get("idempotency-key")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    if let Some(k) = &key
        && let Some(id) = fake.inner.lock().unwrap().keys.get(k).cloned()
    {
        return (
            StatusCode::OK,
            [("idempotent-replayed", "true")],
            Json(session_json(&id, "")),
        )
            .into_response();
    }
    let manifest: Value =
        serde_json::from_str(req["manifest"].as_str().unwrap_or("")).unwrap_or(Value::Null);
    let budget = manifest["budget"]["cost_usd"].as_f64().unwrap_or(1.0);
    let prompt = req["prompt"].as_str().unwrap_or("").to_string();
    // What it does is read from the instructions and the task, not the
    // memory pack between them, which may quote earlier tasks.
    let task = match (prompt.find("## Memory"), prompt.find("Your task:")) {
        (Some(m), Some(t)) if m < t => format!("{}{}", &prompt[..m], &prompt[t..]),
        _ => prompt.clone(),
    };
    let id = {
        let mut inner = fake.inner.lock().unwrap();
        inner.created += 1;
        let id = format!("S{:04}", inner.created);
        inner.sessions.insert(id.clone(), Session::default());
        inner.manifests.insert(id.clone(), manifest.clone());
        inner.prompts.insert(id.clone(), prompt.clone());
        if let Some(k) = key {
            inner.keys.insert(k, id.clone());
        }
        id
    };
    fake.add(&id, "session.started", Value::Null);
    let (f, sid) = (fake.clone(), id.clone());
    tokio::spawn(async move {
        if task.contains("spend") {
            let mut spent = 0.0;
            while spent < budget {
                f.reply(&sid);
                spent += COST;
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            f.end(&sid, "budget_exhausted");
        } else if task.contains("please-crash") {
            f.reply(&sid);
            f.end(&sid, "aborted");
        } else if task.contains("overrun") {
            f.reply(&sid);
            f.end(&sid, "expired");
        } else if task.contains("linger") {
            f.reply(&sid);
            tokio::time::sleep(Duration::from_secs(3)).await;
            f.end(&sid, "completed");
        } else if task
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == "hang")
        {
            // The word, so "exchanges" in a task does not hang it.
            f.reply(&sid);
            loop {
                tokio::time::sleep(Duration::from_millis(5)).await;
                if f.inner.lock().unwrap().sessions[&sid].revoked {
                    break;
                }
            }
            f.end(&sid, "revoked");
        } else {
            f.reply(&sid);
            f.end(&sid, "completed");
        }
    });
    (StatusCode::CREATED, Json(session_json(&id, ""))).into_response()
}

async fn session(State(fake): State<Fake>, Path(id): Path<String>) -> Response {
    let inner = fake.inner.lock().unwrap();
    match inner.sessions.get(&id) {
        Some(s) => Json(session_json(&id, &s.outcome)).into_response(),
        None => (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": { "code": "not_found", "message": "no session" } })),
        )
            .into_response(),
    }
}

#[derive(Deserialize)]
struct After {
    after: i64,
}

async fn events(
    State(fake): State<Fake>,
    Path(id): Path<String>,
    Query(q): Query<After>,
) -> Response {
    let inner = fake.inner.lock().unwrap();
    let Some(s) = inner.sessions.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": { "code": "not_found", "message": "no session" } })),
        )
            .into_response();
    };
    let page: Vec<Value> = s
        .events
        .iter()
        .filter(|e| e["seq"].as_i64().unwrap() > q.after)
        .cloned()
        .collect();
    let next = page
        .last()
        .and_then(|e| e["seq"].as_i64())
        .unwrap_or(q.after);
    Json(json!({ "events": page, "next": next })).into_response()
}

/// The harness's answer: "Here is the draft.", or, for a prompt with a
/// line saying "Say exactly: <words>", those words, so a test can choose
/// what an agent says.
async fn output(State(fake): State<Fake>, Path(id): Path<String>) -> Response {
    let prompt = fake
        .inner
        .lock()
        .unwrap()
        .prompts
        .get(&id)
        .cloned()
        .unwrap_or_default();
    let text = prompt
        .lines()
        .find_map(|l| {
            l.split_once("Say exactly: ")
                .map(|(_, w)| w.trim().to_string())
        })
        .unwrap_or_else(|| "Here is the draft.".to_string());
    json!({ "type": "agent_end",
            "messages": [{ "role": "assistant", "content": [{ "type": "text", "text": text }] }] })
    .to_string()
    .into_response()
}

async fn revoke(State(fake): State<Fake>, Path(id): Path<String>) -> Response {
    let mut inner = fake.inner.lock().unwrap();
    inner.revokes += 1;
    if let Some(s) = inner.sessions.get_mut(&id) {
        s.revoked = true;
    }
    StatusCode::NO_CONTENT.into_response()
}

/// Drops the test databases earlier runs left behind, once a process.
/// Tests never drop their own, so each run clears those of runs whose
/// process is gone (the id is in each name); a run going on beside this
/// one keeps its databases.
#[allow(dead_code)]
pub async fn sweep_left_behind(server: &str) {
    static SWEPT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if SWEPT.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    let Ok((admin, conn)) = tokio_postgres::connect(server, tokio_postgres::NoTls).await else {
        return;
    };
    tokio::spawn(conn);
    let Ok(rows) = admin
        .query(
            "SELECT datname, substring(datname from '_([0-9]+)_')::int8 FROM pg_database
             WHERE datname ~ '^(control_plane_(test|rt|rb)|fella_server_(test|plain)|fella_client_test)_[0-9]+_'",
            &[],
        )
        .await
    else {
        return;
    };
    for r in rows {
        let (name, pid): (String, i64) = (r.get(0), r.get(1));
        let running = pid == i64::from(std::process::id())
            || std::process::Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
        if !running {
            let _ = admin
                .batch_execute(&format!("DROP DATABASE IF EXISTS {name} WITH (FORCE)"))
                .await;
        }
    }
}
