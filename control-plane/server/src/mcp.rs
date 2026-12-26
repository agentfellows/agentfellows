//! The tool gateway's door for agents, `/v1/tools/mcp`: a small stateless
//! MCP server (RFC 0001, step 4). Each POST carries one JSON-RPC message
//! and gets one JSON answer, with no session to keep, so a harness's own
//! MCP client and agent-workspace's `aw-tool` both reach it the same way.
//!
//! A call is a running run's when it carries the run's gateway token and
//! names the run's session, both added by agent-workspace's gateway
//! outside the sandbox. Everything a call does is the runtime library's
//! `gateway`; this file only speaks the protocol.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use runtime::gateway;
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};

use crate::Api;

/// The most one MCP request may be, arguments included.
pub const MAX_REQUEST_BYTES: usize = 1 << 20;

/// The method a harness's hook calls to have a command decided, named by
/// agent-workspace (its RFC 0027; RFC 0066 here).
pub const CHECK_COMMAND: &str = "agent-workspace/check_command";

/// The method a harness's hook calls after a checked command ran, with what
/// it printed.
pub const COMMAND_RAN: &str = "agent-workspace/command_ran";

/// MCP versions this server speaks, newest first. A client asking for one
/// of them gets it; any other gets the newest, and decides for itself.
const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// JSON-RPC's error codes.
const PARSE: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;
const INTERNAL: i64 = -32603;

/// A JSON-RPC error: its code and a sentence.
type RpcError = (i64, String);

pub async fn handle(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Response {
    let header = |name: &str| headers.get(name).and_then(|v| v.to_str().ok());
    let token = header(header::AUTHORIZATION.as_str())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or("");
    let session = header(gateway::SESSION_HEADER).unwrap_or("");
    let run = match api.pool.get().await {
        Ok(conn) => gateway::caller(&**conn, token, session).await,
        Err(e) => Err(e.into()),
    };
    let run = match run {
        Ok(Some(run)) => run,
        Ok(None) => {
            return (StatusCode::UNAUTHORIZED, "not a running run's call\n").into_response();
        }
        Err(e) => {
            eprintln!("fella-server: tool gateway: {e}");
            return (StatusCode::INTERNAL_SERVER_ERROR, "internal error\n").into_response();
        }
    };
    let message: Value = match serde_json::from_slice(&body) {
        Ok(Value::Object(m)) => Value::Object(m),
        Ok(_) => {
            let e = (INVALID_REQUEST, "one JSON-RPC message per request".into());
            return (StatusCode::BAD_REQUEST, reply(&Value::Null, Err(e))).into_response();
        }
        Err(e) => {
            let e = (PARSE, e.to_string());
            return (StatusCode::BAD_REQUEST, reply(&Value::Null, Err(e))).into_response();
        }
    };
    // A notification, such as notifications/initialized, has no id and gets
    // no answer. Neither does a response, which has no method: this server
    // sends the client no requests.
    let (Some(id), Some(method)) = (message.get("id"), message["method"].as_str()) else {
        return StatusCode::ACCEPTED.into_response();
    };
    let raw = raw_arguments(&body);
    let answer = dispatch(&api, &run, method, &message["params"], raw.as_deref()).await;
    reply(id, answer).into_response()
}

/// Just the text of a `tools/call`'s `params.arguments`, as the agent wrote
/// it. A `serde_json::Value` keeps an object's keys sorted, so a tool that
/// reads their order (`show`, when it keeps a failed canvas as text) is
/// given this beside the value.
fn raw_arguments(body: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct Message<'a> {
        #[serde(borrow)]
        params: Option<Params<'a>>,
    }
    #[derive(Deserialize)]
    struct Params<'a> {
        #[serde(borrow)]
        arguments: Option<&'a RawValue>,
    }
    let message: Message = serde_json::from_slice(body).ok()?;
    Some(message.params?.arguments?.get().to_string())
}

async fn dispatch(
    api: &Api,
    run: &runtime::runs::Run,
    method: &str,
    params: &Value,
    raw: Option<&str>,
) -> Result<Value, RpcError> {
    let internal = |e: runtime::Error| {
        eprintln!("fella-server: tool gateway: run {}: {e}", run.id);
        (INTERNAL, "the call could not be done".to_string())
    };
    match method {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().unwrap_or("");
            let version = PROTOCOL_VERSIONS
                .iter()
                .find(|v| **v == asked)
                .unwrap_or(&PROTOCOL_VERSIONS[0]);
            Ok(json!({
                "protocolVersion": version,
                "capabilities": { "tools": {} },
                "serverInfo": { "name": "fella-server", "title": "The project's tools", "version": "1" },
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => {
            let conn = api.pool.get().await.map_err(|e| internal(e.into()))?;
            let tools: Vec<Value> = gateway::tools_of(&**conn, run)
                .await
                .map_err(internal)?
                .into_iter()
                .map(|t| {
                    json!({ "name": t.name, "description": t.description, "inputSchema": t.input_schema })
                })
                .collect();
            Ok(json!({ "tools": tools }))
        }
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return Err((INVALID_PARAMS, "a tool name is required".into()));
            };
            let answer = gateway::call(
                &api.pool,
                &api.http,
                &api.broker,
                api.wakes.as_ref(),
                run,
                name,
                params["arguments"].clone(),
                raw,
            )
            .await
            .map_err(internal)?;
            // The tool's own failure, or a refusal, is an answer the agent
            // reads and can act on, not a protocol error.
            Ok(match answer.result {
                Ok(out) => json!({
                    "content": [{ "type": "text", "text": out.to_string() }],
                    "structuredContent": out,
                }),
                Err(why) => {
                    json!({ "content": [{ "type": "text", "text": why }], "isError": true })
                }
            })
        }
        // Not a tool: the harness's own hook asks it before the harness's
        // shell runs a command (RFC 0066), so it is not in `tools/list` and
        // the agent is never offered it.
        CHECK_COMMAND => {
            let Some(command) = params["command"].as_str() else {
                return Err((INVALID_PARAMS, "a command is required".into()));
            };
            let folder = params["cwd"].as_str().unwrap_or("/workspace");
            // The scripts the command names, as the hook found them in the
            // sandbox, for the project's judge (RFC 0066 section 4).
            let scripts: Vec<runtime::judge::Script> =
                serde_json::from_value(params["scripts"].clone()).unwrap_or_default();
            let answer =
                gateway::decide_command(&api.pool, &api.broker, run, command, folder, scripts)
                    .await
                    .map_err(internal)?;
            // A command that waits is held here for a person's decision:
            // the hook waits on this answer, up to ten minutes.
            let answer = gateway::hold_command(&api.pool, run, answer)
                .await
                .map_err(internal)?;
            Ok(json!(answer))
        }
        COMMAND_RAN => {
            let Some(command) = params["command"].as_str() else {
                return Err((INVALID_PARAMS, "a command is required".into()));
            };
            let output = params["output"].as_str().unwrap_or("");
            let failed = params["failed"].as_bool().unwrap_or(false);
            gateway::command_ran(&api.pool, run, command, output, failed)
                .await
                .map_err(internal)?;
            Ok(json!({}))
        }
        other => Err((METHOD_NOT_FOUND, format!("method not found: {other}"))),
    }
}

/// A JSON-RPC response.
fn reply(id: &Value, answer: Result<Value, RpcError>) -> Json<Value> {
    Json(match answer {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err((code, message)) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
        }
    })
}
