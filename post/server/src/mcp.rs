//! The MCP server (RFC 0005): an agent's inbox as tools, for a key good for
//! one address. Stateless streamable HTTP: one JSON-RPC 2.0 message per
//! POST, one JSON answer.
//!
//! Every tool goes through the same store calls as the HTTP API, with the
//! key's address as the only address it can act for, so every rule, limit
//! and the hook apply unchanged.

use axum::Extension;
use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::Error;
use crate::api::{ApiError, limit, post_as, send_as, states};
use crate::model::{Caller, NewMessage, NewPost, new_id};
use crate::server::App;

const PROTOCOL_VERSION: &str = "2025-06-18";

// JSON-RPC 2.0's error codes.
const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

/// The server never starts a stream, so `GET` is refused, as the transport
/// allows.
pub async fn no_stream() -> Response {
    (
        StatusCode::METHOD_NOT_ALLOWED,
        "this MCP server answers POST only",
    )
        .into_response()
}

pub async fn handle(
    State(app): State<App>,
    Extension(caller): Extension<Caller>,
    body: Bytes,
) -> Response {
    let Some(address) = caller.address.clone() else {
        return ApiError(Error::Forbidden(
            "the MCP server takes a key for one address (POST /v1/keys)".into(),
        ))
        .into_response();
    };
    let Ok(request) = serde_json::from_slice::<Value>(&body) else {
        return rpc_error(Value::Null, PARSE_ERROR, "not JSON");
    };
    if request["jsonrpc"] != "2.0" || !request["method"].is_string() {
        return rpc_error(
            request["id"].clone(),
            INVALID_REQUEST,
            "not a JSON-RPC 2.0 request",
        );
    }
    // A message without an id is a notification: nothing to answer.
    let Some(id) = request.get("id").cloned() else {
        return StatusCode::ACCEPTED.into_response();
    };
    let params = request.get("params").cloned().unwrap_or(json!({}));
    let result = match request["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": { "tools": { "listChanged": false } },
            "serverInfo": { "name": "agent-post", "version": env!("CARGO_PKG_VERSION") },
            "instructions": format!("Your mailbox. You are {address:?}. Fetch new mail with inbox_fetch, acknowledge what you have dealt with, and send as yourself.")
        }),
        "ping" => json!({}),
        "tools/list" => {
            json!({ "tools": Tool::ALL.iter().map(|t| t.describe()).collect::<Vec<_>>() })
        }
        "tools/call" => {
            let Some(tool) = params["name"].as_str().and_then(Tool::from_name) else {
                return rpc_error(id, INVALID_PARAMS, &format!("no tool {}", params["name"]));
            };
            let arguments = params.get("arguments").cloned().unwrap_or(json!({}));
            match call(&app, &caller, &address, tool, arguments).await {
                Ok(value) => json!({
                    "content": [{ "type": "text", "text": value.to_string() }],
                    "structuredContent": value,
                    "isError": false
                }),
                // A tool's failure is the agent's to read and act on, so it is
                // a result, not a protocol error.
                Err(Failure::Tool(e)) => json!({
                    "content": [{ "type": "text", "text": format!("{}: {}", e.code(), crate::api::public_message(&e)) }],
                    "isError": true
                }),
                Err(Failure::Arguments(message)) => return rpc_error(id, INVALID_PARAMS, &message),
            }
        }
        other => return rpc_error(id, METHOD_NOT_FOUND, &format!("no method {other:?}")),
    };
    Json(json!({ "jsonrpc": "2.0", "id": id, "result": result })).into_response()
}

fn rpc_error(id: Value, code: i64, message: &str) -> Response {
    Json(json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }))
        .into_response()
}

/// The tools an agent has.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Tool {
    InboxFetch,
    InboxList,
    InboxAck,
    Send,
    ThreadRead,
    RoomList,
    RoomRead,
    RoomPost,
    Whoami,
}

impl Tool {
    const ALL: [Tool; 9] = [
        Tool::InboxFetch,
        Tool::InboxList,
        Tool::InboxAck,
        Tool::Send,
        Tool::ThreadRead,
        Tool::RoomList,
        Tool::RoomRead,
        Tool::RoomPost,
        Tool::Whoami,
    ];

    fn name(self) -> &'static str {
        match self {
            Tool::InboxFetch => "inbox_fetch",
            Tool::InboxList => "inbox_list",
            Tool::InboxAck => "inbox_ack",
            Tool::Send => "send",
            Tool::ThreadRead => "thread_read",
            Tool::RoomList => "room_list",
            Tool::RoomRead => "room_read",
            Tool::RoomPost => "room_post",
            Tool::Whoami => "whoami",
        }
    }

    fn from_name(name: &str) -> Option<Tool> {
        Tool::ALL.into_iter().find(|t| t.name() == name)
    }

    /// The tool as `tools/list` shows it: a name, what it does, and the JSON
    /// Schema of its arguments.
    fn describe(self) -> Value {
        let limit = json!({ "type": "integer", "minimum": 1, "maximum": 500, "description": "At most this many, default 50" });
        let (description, properties, required) = match self {
            Tool::InboxFetch => (
                "Take your new mail, oldest first. It is marked read. Call this at the start of your work.",
                json!({ "limit": limit }),
                json!([]),
            ),
            Tool::InboxList => (
                "List your inbox without changing it.",
                json!({ "state": { "type": "string", "enum": ["delivered", "read", "acknowledged"] }, "limit": limit }),
                json!([]),
            ),
            Tool::InboxAck => (
                "Acknowledge messages you have dealt with, by id.",
                json!({ "ids": { "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": 500 } }),
                json!(["ids"]),
            ),
            Tool::Send => (
                "Send a message as yourself to an address or a channel.",
                json!({
                    "recipient": { "type": "string", "description": "An address or a channel" },
                    "body": { "type": "string" },
                    "kind": { "type": "string", "description": "A short word, such as request or reply. Default note" },
                    "thread": { "type": "string", "description": "The conversation this belongs to" },
                    "in_reply_to": { "type": "string", "description": "The id of the message this answers" },
                    "dedup_key": { "type": "string", "description": "Makes a retried send harmless. Without one, each call sends again" }
                }),
                json!(["recipient", "body"]),
            ),
            Tool::ThreadRead => (
                "Read a thread's messages that you sent or received, in order.",
                json!({ "thread": { "type": "string" }, "limit": limit }),
                json!(["thread"]),
            ),
            Tool::RoomList => (
                "The rooms you are a member of, each with how many posts you have not read.",
                json!({}),
                json!([]),
            ),
            Tool::RoomRead => (
                "Read a room's posts since you last read it, oldest first. Read a room when your work needs its news; posts that need you will tag you and reach your inbox.",
                json!({ "room": { "type": "string" }, "limit": limit }),
                json!(["room"]),
            ),
            Tool::RoomPost => (
                "Post to a room you are a member of. It wakes nobody, unless you tag members by name in mentions.",
                json!({
                    "room": { "type": "string" },
                    "body": { "type": "string" },
                    "mentions": { "type": "array", "items": { "type": "string" }, "description": "Members to tag: each gets the post in its inbox" },
                    "kind": { "type": "string", "description": "A short word, default note" },
                    "thread": { "type": "string" },
                    "in_reply_to": { "type": "string", "description": "The id of the post this answers" },
                    "dedup_key": { "type": "string", "description": "Makes a retried post harmless" }
                }),
                json!(["room", "body"]),
            ),
            Tool::Whoami => ("Your own address.", json!({}), json!([])),
        };
        json!({
            "name": self.name(),
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required, "additionalProperties": false }
        })
    }
}

enum Failure {
    /// The arguments do not fit the tool's schema.
    Arguments(String),
    /// The call was refused or failed, as the HTTP API would refuse it.
    Tool(Error),
}

impl From<Error> for Failure {
    fn from(e: Error) -> Failure {
        Failure::Tool(e)
    }
}

fn arguments<T: DeserializeOwned>(value: Value) -> Result<T, Failure> {
    serde_json::from_value(value).map_err(|e| Failure::Arguments(format!("arguments: {e}")))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FetchArgs {
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    state: Option<String>,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AckArgs {
    ids: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SendArgs {
    recipient: String,
    body: String,
    kind: Option<String>,
    thread: Option<String>,
    in_reply_to: Option<String>,
    dedup_key: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThreadArgs {
    thread: String,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArgs {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoomReadArgs {
    room: String,
    limit: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RoomPostArgs {
    room: String,
    body: String,
    mentions: Option<Vec<String>>,
    kind: Option<String>,
    thread: Option<String>,
    in_reply_to: Option<String>,
    dedup_key: Option<String>,
}

async fn call(
    app: &App,
    caller: &Caller,
    me: &str,
    tool: Tool,
    args: Value,
) -> Result<Value, Failure> {
    let ns = &caller.namespace;
    match tool {
        Tool::InboxFetch => {
            let a: FetchArgs = arguments(args)?;
            Ok(json!({ "deliveries": app.store.fetch(ns, me, limit(a.limit)?).await? }))
        }
        Tool::InboxList => {
            let a: ListArgs = arguments(args)?;
            let states = states(a.state.as_deref())?;
            Ok(json!({ "deliveries": app.store.inbox(ns, me, states, limit(a.limit)?).await? }))
        }
        Tool::InboxAck => {
            let a: AckArgs = arguments(args)?;
            Ok(json!({ "acknowledged": app.store.ack(ns, me, a.ids).await? }))
        }
        Tool::Send => {
            let a: SendArgs = arguments(args)?;
            let m = NewMessage {
                dedup_key: a.dedup_key.unwrap_or_else(|| new_id("mcp_")),
                sender: me.to_string(),
                recipient: a.recipient,
                kind: a.kind.unwrap_or("note".to_string()),
                body: a.body,
                thread: a.thread,
                in_reply_to: a.in_reply_to,
                labels: None,
            };
            let (message, duplicate) = send_as(app, caller, m).await?;
            Ok(json!({ "message": message, "duplicate": duplicate }))
        }
        Tool::ThreadRead => {
            let a: ThreadArgs = arguments(args)?;
            let messages = app
                .store
                .thread(ns, &a.thread, limit(a.limit)?, Some(me))
                .await?;
            Ok(json!({ "thread": a.thread, "messages": messages }))
        }
        Tool::RoomList => {
            let _: NoArgs = arguments(args)?;
            Ok(json!({ "rooms": app.store.rooms(ns, Some(me), Some(me)).await? }))
        }
        Tool::RoomRead => {
            let a: RoomReadArgs = arguments(args)?;
            let posts = app.store.read_new(ns, &a.room, me, limit(a.limit)?).await?;
            Ok(json!({ "room": a.room, "posts": posts }))
        }
        Tool::RoomPost => {
            let a: RoomPostArgs = arguments(args)?;
            let p = NewPost {
                dedup_key: a.dedup_key.unwrap_or_else(|| new_id("mcp_")),
                sender: me.to_string(),
                body: a.body,
                kind: a.kind,
                thread: a.thread,
                in_reply_to: a.in_reply_to,
                labels: None,
                mentions: a.mentions,
            };
            let (post, duplicate) = post_as(app, caller, &a.room, p).await?;
            Ok(json!({ "post": post, "duplicate": duplicate }))
        }
        Tool::Whoami => {
            let _: NoArgs = arguments(args)?;
            Ok(json!({ "address": me }))
        }
    }
}
