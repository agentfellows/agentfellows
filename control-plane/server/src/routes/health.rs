//! Health, metrics and the API's description: the routes that need no
//! project, or only read how the server is doing.

use std::sync::atomic::{AtomicI64, Ordering};

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::{Answer, Api, Caller, OPENAPI};

/// The counters, in Prometheus' text format. They are counts only, so they
/// need no key; the server answers on its own machine unless told
/// otherwise.
pub(crate) async fn metrics(State(api): State<Api>) -> Response {
    let c = &api.counters;
    let mut text = String::new();
    for (name, help, value) in [
        (
            "fella_requests_total",
            "Requests answered since the server started.",
            &c.requests,
        ),
        (
            "fella_refused_total",
            "Requests answered with a 4xx status.",
            &c.refused,
        ),
        (
            "fella_failed_total",
            "Requests answered with a 5xx status.",
            &c.failed,
        ),
        (
            "fella_replayed_total",
            "Requests answered from an idempotency key.",
            &c.replayed,
        ),
        (
            "fella_runs_requested_total",
            "Runs asked for.",
            &c.runs_requested,
        ),
        (
            "fella_runs_blocked_total",
            "Runs pre-flight kept from starting.",
            &c.runs_blocked,
        ),
    ] {
        text.push_str(&format!(
            "# HELP {name} {help}\n# TYPE {name} counter\n{name} {}\n",
            value.load(Ordering::Relaxed)
        ));
    }
    (
        [(
            axum::http::header::CONTENT_TYPE,
            "text/plain; version=0.0.4",
        )],
        text,
    )
        .into_response()
}

pub(crate) async fn health() -> Json<Value> {
    Json(json!({ "ok": true }))
}

/// One part of the server, as `/v1/health/parts` shows it.
fn part(name: &str, status: &str, detail: impl Into<String>) -> Value {
    json!({ "name": name, "status": status, "detail": detail.into() })
}

/// A worker that notes when it finishes a turn: running if it did within
/// `fresh` seconds, down if it did before but not lately, not set up if
/// it never has.
fn worker_part(name: &str, beat: &AtomicI64, fresh: i64, what: &str) -> Value {
    let at = beat.load(Ordering::Relaxed);
    if at == 0 {
        return part(name, "not set up", format!("{what}: it has not run"));
    }
    let ago = (chrono::Utc::now().timestamp() - at).max(0);
    if ago <= fresh {
        part(name, "ok", format!("{what}: last ran {ago}s ago"))
    } else {
        part(name, "down", format!("{what}: last ran {ago}s ago"))
    }
}

/// The server's parts, each well or not: the database, the broker, and
/// the workers that run inside the server (RFC 0008). `/v1/health` stays
/// the cheap answer for a probe.
pub(crate) async fn health_parts(State(api): State<Api>, _caller: Caller) -> Answer {
    let database = match api.pool.get().await {
        Ok(conn) => match conn.query_one("SELECT 1", &[]).await {
            Ok(_) => part("database", "ok", "answering"),
            Err(e) => part("database", "down", e.to_string()),
        },
        Err(e) => part("database", "down", e.to_string()),
    };
    let broker = match api.broker.status().await {
        Ok(s) if s.status == "ok" => part("broker", "ok", s.describe),
        Ok(s) => part("broker", "down", s.detail),
        Err(why) => part("broker", "down", why),
    };
    let shifts = match api.wakes {
        Some(_) => part(
            "agent-shift",
            "ok",
            "the worker that turns wakes into shifts",
        ),
        None => part("agent-shift", "not set up", "wakes are not running"),
    };
    let herald = match &api.notices_sent {
        Some(sent) if sent.has_changed().is_ok() => {
            part("agent-herald", "ok", "the worker that routes notices")
        }
        Some(_) => part("agent-herald", "down", "the notices worker has stopped"),
        None => part("agent-herald", "not set up", "notices are not running"),
    };
    // Each sandbox host the profiles name (RFC 0062), as the worker last
    // heard from it.
    let hosts = match api.pool.get().await {
        Ok(conn) => runtime::sandbox_hosts::list(&**conn)
            .await
            .unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let c = &api.counters;
    let mut parts = vec![
        database,
        broker,
        shifts,
        herald,
        worker_part(
            "run-worker",
            &c.run_worker_beat,
            30,
            "starts and follows runs",
        ),
        worker_part(
            "event-webhook",
            &c.events_beat,
            30,
            "sends the audit chain to the application",
        ),
        // Every 30 cycles of the worker, so about every 30 seconds.
        worker_part(
            "escalation-check",
            &c.escalations_beat,
            300,
            "steps stuck work through its policy",
        ),
    ];
    // The pool of hosts on demand, when the server has one.
    if let Some(host_pool) = runtime::host_pool::get()
        && let Ok(conn) = api.pool.get().await
        && let Ok((starting, ready, spent)) = runtime::host_pool::summary(&**conn).await
    {
        let problem = host_pool.last_problem();
        let c = &host_pool.config;
        parts.push(part(
            "sandbox host pool",
            if problem.is_empty() { "ok" } else { "down" },
            format!(
                "{ready} ready and {starting} starting, of {} to {} {} hosts in {}; {spent:.2} spent on them{}",
                c.min,
                c.max,
                c.server_type,
                c.location,
                if problem.is_empty() { String::new() } else { format!("; {problem}") }
            ),
        ));
    }
    for h in hosts {
        let runs = match h.runs {
            1 => "1 run going".to_string(),
            n => format!("{n} runs going"),
        };
        parts.push(part(
            &format!("sandbox host {}", h.url),
            if h.ok { "ok" } else { "down" },
            format!("{}; {runs}", h.detail),
        ));
    }
    Ok(Json(json!({ "parts": parts })).into_response())
}

pub(crate) async fn openapi() -> Response {
    (
        [(axum::http::header::CONTENT_TYPE, "application/json")],
        OPENAPI,
    )
        .into_response()
}
