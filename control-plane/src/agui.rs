//! A run as AG-UI events (RFC 0015): what an application shows while an
//! agent works, in the shape AG-UI's clients know, built from what the
//! server already holds. The run's lifecycle is its own; each tool call
//! is the gateway's record of it, its arguments and its result; the text
//! is the harness's output; a proposal waiting for a person is a custom
//! event. Nothing here comes from the agent's say-so about what it did.
//!
//! The events are answered as the run's list so far, each with a key that
//! never changes, so a client shows each once however often it asks.

use serde::Serialize;
use serde_json::{Value, json};
use tokio_postgres::GenericClient;

use crate::Error;
use crate::memory;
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
    for r in &calls {
        let (id, tool, arguments): (String, String, Value) = (r.get(0), r.get(1), r.get(2));
        let (result, refused): (Option<Value>, Option<String>) = (r.get(3), r.get(4));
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
    let proposals = c
        .query(
            "SELECT id::text, tool, arguments, status FROM agent_runtime.proposals
             WHERE run_id::text = $1 ORDER BY created_at, id",
            &[&run.id],
        )
        .await?;
    for r in &proposals {
        let (id, tool, arguments, status): (String, String, Value, String) =
            (r.get(0), r.get(1), r.get(2), r.get(3));
        // Each change of its status is an event of its own.
        out.push(keyed(
            format!("proposal.{id}.{status}"),
            json!({ "type": "CUSTOM", "name": "proposal",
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
            keyed(
                "run.finished",
                json!({ "type": "RUN_FINISHED", "threadId": thread, "runId": run.id,
                        "result": { "outcome": outcome } }),
            )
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

/// `text` within [`MAX_RESULT`] characters.
fn cut(text: &str) -> String {
    if text.chars().count() <= MAX_RESULT {
        return text.to_string();
    }
    let kept: String = text.chars().take(MAX_RESULT - 1).collect();
    format!("{kept}…")
}
