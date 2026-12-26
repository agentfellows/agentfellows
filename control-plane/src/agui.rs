//! A run as AG-UI events (RFC 0015): what an application shows while an
//! agent works, in the shape AG-UI's clients know, built from what the
//! server already holds. The run's lifecycle is its own; each tool call
//! is the gateway's record of it, its arguments and its result; the text
//! is the harness's output; a canvas the agent showed is a custom event in
//! the place of its `show` call (RFC 0074); a proposal is a custom event, and one left
//! waiting for a person when the run ends is AG-UI's interrupt. Nothing
//! here comes from the agent's say-so about what it did.
//!
//! The events are answered as the run's list so far, each with a key that
//! never changes, so a client shows each once however often it asks.

use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{Value, json};
use tokio_postgres::GenericClient;

use crate::Error;
use crate::memory;
use crate::proposals;
use crate::runs::Run;

/// The most characters of a tool's result an event carries: an answer can
/// be a page, and the client draws a card from it, not a dump.
pub const MAX_RESULT: usize = 4_000;

/// One AG-UI event, under the key a client knows it by.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Keyed {
    pub key: String,
    pub event: Value,
}

fn keyed(key: impl Into<String>, event: Value) -> Keyed {
    Keyed {
        key: key.into(),
        event,
    }
}

/// The run's events so far: started, its tool calls and proposals in the
/// order they happened, its text, and how it ended once it has. `output`
/// is the harness's output as the session has it.
pub async fn events<C: GenericClient>(c: &C, run: &Run, output: &str) -> Result<Vec<Keyed>, Error> {
    let thread = memory::thread_of(run).unwrap_or_else(|| run.id.clone());
    let mut out = vec![keyed(
        "run.started",
        json!({ "type": "RUN_STARTED", "threadId": thread, "runId": run.id }),
    )];
    let calls = c
        .query(
            "SELECT id::text, tool, arguments, result, refused_by FROM agent_runtime.tool_calls
             WHERE run_id::text = $1 ORDER BY created_at, id",
            &[&run.id],
        )
        .await?;
    let canvases = crate::canvases::of_run(c, &run.id).await?;
    for r in &calls {
        let (id, tool, arguments): (String, String, Value) = (r.get(0), r.get(1), r.get(2));
        let (result, refused): (Option<Value>, Option<String>) = (r.get(3), r.get(4));
        // A `show` call is not drawn as a tool call: the canvas it kept takes
        // its place, so a page that draws calls as cards does not draw one
        // answer twice and the arguments, which can be large, are not sent
        // twice. A call refused for repair or by a limit kept none and is
        // left out too; it stays in the run's record and the audit trail.
        if tool == crate::canvases::TOOL {
            let kept = result
                .as_ref()
                .and_then(|v| v["canvas"].as_i64())
                .and_then(|n| canvases.iter().find(|canvas| i64::from(canvas.n) == n));
            if let Some(canvas) = kept {
                out.push(keyed(
                    format!("canvas.{}", canvas.id),
                    json!({ "type": "CUSTOM", "name": "canvas", "value": canvas.event_value() }),
                ));
                // Each answer to a question on it is an event of its own, so
                // a page that streams marks the question settled. The canvas
                // event is not rewritten.
                for (block, answer) in canvas.answers.as_object().into_iter().flatten() {
                    out.push(keyed(
                        format!("canvas.{}.answered.{block}", canvas.id),
                        json!({ "type": "CUSTOM", "name": "canvas_answer",
                                "value": { "id": canvas.id, "n": canvas.n,
                                           "block": block, "answer": answer } }),
                    ));
                }
            }
            continue;
        }
        out.push(keyed(
            format!("call.{id}.start"),
            json!({ "type": "TOOL_CALL_START", "toolCallId": id, "toolCallName": tool }),
        ));
        out.push(keyed(
            format!("call.{id}.args"),
            json!({ "type": "TOOL_CALL_ARGS", "toolCallId": id, "delta": arguments.to_string() }),
        ));
        out.push(keyed(
            format!("call.{id}.end"),
            json!({ "type": "TOOL_CALL_END", "toolCallId": id }),
        ));
        let content = match (&result, &refused) {
            (_, Some(by)) => Some(format!("refused by {by}")),
            (Some(v), None) => Some(cut(&match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            })),
            (None, None) => None,
        };
        if let Some(content) = content {
            out.push(keyed(
                format!("call.{id}.result"),
                json!({ "type": "TOOL_CALL_RESULT", "messageId": format!("result-{id}"),
                        "toolCallId": id, "role": "tool", "content": content }),
            ));
        }
    }
    // The call that made a proposal has its id in its answer: `approval_id`,
    // or `proposal_id` in a run recorded before 0.2.0 (RFC 0065).
    let proposals = c
        .query(
            "SELECT id::text, tool, arguments, status, decided_at, expires_at,
                 (SELECT c.id::text FROM agent_runtime.tool_calls c
                  WHERE c.run_id = p.run_id AND c.tool = p.tool
                    AND coalesce(c.result->>'approval_id', c.result->>'proposal_id') = p.id::text LIMIT 1)
             FROM agent_runtime.proposals p
             WHERE p.run_id::text = $1 ORDER BY p.created_at, p.id",
            &[&run.id],
        )
        .await?;
    // Those left waiting for a person when the run ended.
    let mut interrupts: Vec<Value> = Vec::new();
    for r in &proposals {
        let (id, tool, arguments, status): (String, String, Value, String) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        if proposals::interrupts(run, r.get(4)) {
            interrupts.push(interrupt(&id, &tool, r.get(5), r.get(6)));
        }
        // Each change of its status is an event of its own.
        out.push(keyed(
            format!("approval.{id}.{status}"),
            json!({ "type": "CUSTOM", "name": "approval",
                    "value": { "id": id, "tool": tool, "arguments": arguments, "status": status } }),
        ));
    }
    for (i, text) in
        crate::sessions::texts(run.harness.as_deref().unwrap_or("pi"), output.as_bytes())
            .into_iter()
            .enumerate()
    {
        let message = format!("text-{}-{i}", run.id);
        out.push(keyed(
            format!("text.{i}.start"),
            json!({ "type": "TEXT_MESSAGE_START", "messageId": message, "role": "assistant" }),
        ));
        out.push(keyed(
            format!("text.{i}.content"),
            json!({ "type": "TEXT_MESSAGE_CONTENT", "messageId": message, "delta": text }),
        ));
        out.push(keyed(
            format!("text.{i}.end"),
            json!({ "type": "TEXT_MESSAGE_END", "messageId": message }),
        ));
    }
    if run.status == "ended" {
        out.push(keyed(
            "run.cost",
            json!({ "type": "CUSTOM", "name": "cost", "value": { "usd": run.cost_usd } }),
        ));
        let outcome = run.outcome.as_deref().unwrap_or("ended");
        out.push(if outcome == "done" {
            let mut event = json!({ "type": "RUN_FINISHED", "threadId": thread, "runId": run.id,
                                    "result": { "outcome": outcome } });
            if !interrupts.is_empty() {
                event["outcome"] = json!({ "type": "interrupt", "interrupts": interrupts });
            }
            keyed("run.finished", event)
        } else {
            let why = if run.reason.trim().is_empty() {
                outcome.to_string()
            } else {
                format!("{outcome}: {}", run.reason)
            };
            keyed(
                "run.error",
                json!({ "type": "RUN_ERROR", "message": why, "code": outcome }),
            )
        });
    }
    Ok(out)
}

/// A proposal waiting for a person, as AG-UI's interrupt: its id is the
/// proposal's, which is decided through the proposal's own routes.
fn interrupt(id: &str, tool: &str, expires_at: DateTime<Utc>, call: Option<String>) -> Value {
    let mut out = json!({
        "id": id,
        "reason": "confirmation",
        "message": format!("{tool} waits for a person's approval."),
        "expiresAt": crate::gojson::time(&expires_at),
    });
    // AG-UI's `tool_call` must name the call.
    if let Some(call) = call {
        out["reason"] = json!("tool_call");
        out["toolCallId"] = json!(call);
    }
    out
}

/// `text` within [`MAX_RESULT`] characters.
fn cut(text: &str) -> String {
    if text.chars().count() <= MAX_RESULT {
        return text.to_string();
    }
    let kept: String = text.chars().take(MAX_RESULT - 1).collect();
    format!("{kept}…")
}
