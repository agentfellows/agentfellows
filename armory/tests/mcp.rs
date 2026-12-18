//! An MCP server's sign-in found, a client registered, its tools listed
//! over two pages (one as a stream of events) and one called, against a
//! stand-in on this machine.

use std::sync::{Arc, Mutex};

use agent_armory::Level;
use agent_armory::mcp::{Mcp, SignIn};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use serde_json::{Value, json};

const TOKEN: &str = "at-mcp-1";

/// The key the stand-in also takes, in its own header (RFC 0071).
const KEY: &str = "desk-key-42";

fn bearer() -> SignIn {
    SignIn::Bearer(TOKEN.into())
}

async fn stand_in() -> (String, Arc<Mutex<Vec<String>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (b1, b2, b3) = (base.clone(), base.clone(), base.clone());
    let s1 = seen.clone();
    let app = axum::Router::new()
        .route(
            "/mcp",
            post(
                move |headers: HeaderMap, axum::Json(m): axum::Json<Value>| {
                    let seen = s1.clone();
                    let base = b1.clone();
                    async move { mcp(&base, &headers, m, &seen) }
                },
            ),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(move || {
                let base = b2.clone();
                async move {
                    axum::Json(json!({
                        "resource": format!("{base}/mcp"),
                        "authorization_servers": [base],
                        "scopes_supported": ["read", "write"],
                    }))
                }
            }),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(move || {
                let base = b3.clone();
                async move {
                    axum::Json(json!({
                        "issuer": base,
                        "authorization_endpoint": format!("{base}/authorize"),
                        "token_endpoint": format!("{base}/token"),
                        "registration_endpoint": format!("{base}/register"),
                        "code_challenge_methods_supported": ["S256"],
                    }))
                }
            }),
        )
        .route(
            "/register",
            post(|axum::Json(r): axum::Json<Value>| async move {
                assert_eq!(r["token_endpoint_auth_method"], "none");
                assert_eq!(r["client_name"], "Desk");
                (
                    StatusCode::CREATED,
                    axum::Json(
                        json!({ "client_id": "dyn-1", "redirect_uris": r["redirect_uris"] }),
                    ),
                )
            }),
        );
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, seen)
}

fn mcp(base: &str, headers: &HeaderMap, m: Value, seen: &Mutex<Vec<String>>) -> Response {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    let key = headers.get("x-api-key").and_then(|v| v.to_str().ok());
    if key.is_some_and(|k| k != KEY) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if bearer != format!("Bearer {TOKEN}") && key != Some(KEY) {
        let how = format!(
            r#"Bearer realm="OAuth", resource_metadata="{base}/.well-known/oauth-protected-resource/mcp""#
        );
        return (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, how)]).into_response();
    }
    let method = m["method"].as_str().unwrap_or_default().to_string();
    let session = headers
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("-")
        .to_string();
    seen.lock().unwrap().push(format!("{method} {session}"));
    let id = m["id"].clone();
    let reply = |result: Value| json!({ "jsonrpc": "2.0", "id": id, "result": result });
    match method.as_str() {
        "initialize" => (
            [("mcp-session-id", "s-1")],
            axum::Json(reply(json!({ "protocolVersion": "2025-06-18", "capabilities": {} }))),
        )
            .into_response(),
        "notifications/initialized" => StatusCode::ACCEPTED.into_response(),
        "tools/list" if m["params"]["cursor"].is_null() => axum::Json(reply(json!({
            "tools": [
                { "name": "list_issues", "title": "List issues", "description": "Lists issues.",
                  "inputSchema": { "type": "object" }, "annotations": { "readOnlyHint": true } },
                { "name": "create_issue", "description": "Creates an issue.",
                  "inputSchema": { "type": "object", "properties": { "title": { "type": "string" } } },
                  "annotations": { "destructiveHint": false },
                  "_meta": { "ui": { "resourceUri": "ui://issues/new", "visibility": ["model", "app"] } } },
                // Kept for the server's own screen: no agent's tool.
                { "name": "close_board", "description": "Closes the board.",
                  "_meta": { "ui": { "resourceUri": "ui://issues/board", "visibility": ["app"] } } },
            ],
            "nextCursor": "p2",
        })))
        .into_response(),
        "tools/list" => {
            let event = format!(
                "event: message\ndata: {}\n\n",
                reply(json!({ "tools": [{ "name": "delete_issue", "description": "Deletes an issue." }] }))
            );
            ([(header::CONTENT_TYPE, "text/event-stream")], event).into_response()
        }
        "tools/call" if m["params"]["name"] == "create_issue" => axum::Json(reply(json!({
            "content": [{ "type": "text", "text": format!("Created {}", m["params"]["arguments"]["title"]) }],
        })))
        .into_response(),
        "tools/call" => axum::Json(reply(json!({
            "content": [{ "type": "text", "text": "No such issue" }], "isError": true,
        })))
        .into_response(),
        _ => StatusCode::BAD_REQUEST.into_response(),
    }
}

/// A server cannot have a person sign in to another one.
#[tokio::test]
async fn a_sign_in_is_for_the_server_asked() {
    let app = axum::Router::new()
        .route(
            "/mcp",
            axum::routing::post(|| async { StatusCode::UNAUTHORIZED }),
        )
        .route(
            "/.well-known/oauth-protected-resource/mcp",
            get(|| async {
                axum::Json(json!({
                    "resource": "http://127.0.0.1:1/mcp",
                    "authorization_servers": ["http://127.0.0.1:1"],
                }))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let m = Mcp::new("test").unwrap().reaching_this_machine();
    let why = m.discover(&server).await.unwrap_err();
    assert!(why.contains("another server"), "{why}");
}

#[tokio::test]
async fn a_servers_tools_are_found_and_called() {
    let (base, seen) = stand_in().await;
    let server = format!("{base}/mcp");
    let strict = Mcp::new("test").unwrap();
    assert!(
        strict.discover(&server).await.is_err(),
        "plain http is only for this machine's tests"
    );
    let m = Mcp::new("test").unwrap().reaching_this_machine();

    let found = m.discover(&server).await.unwrap();
    assert_eq!(found.oauth.authorize, format!("{base}/authorize"));
    assert_eq!(found.oauth.token, format!("{base}/token"));
    assert_eq!(found.oauth.resource.as_deref(), Some(server.as_str()));
    assert_eq!(found.scopes, ["read", "write"]);
    let registered = m
        .register(
            found.registration.as_deref().unwrap(),
            "Desk",
            "http://127.0.0.1:7080/v1/oauth/callback",
        )
        .await
        .unwrap();
    assert_eq!(registered.client_id, "dyn-1");

    let tools = m.tools(&server, &bearer()).await.unwrap();
    let names: Vec<(&str, Level)> = tools.iter().map(|t| (t.name.as_str(), t.level)).collect();
    assert_eq!(
        names,
        [
            ("list_issues", Level::Read),
            ("create_issue", Level::Write),
            ("delete_issue", Level::Destructive),
        ]
    );
    assert_eq!(tools[0].title.as_deref(), Some("List issues"));

    let made = m
        .call(
            &server,
            &bearer(),
            "create_issue",
            &json!({ "title": "Crossing" }),
        )
        .await
        .unwrap();
    assert_eq!(made, json!({ "text": "Created \"Crossing\"" }));
    let err = m
        .call(&server, &bearer(), "delete_issue", &json!({ "id": "x" }))
        .await
        .unwrap_err();
    assert_eq!(err, "delete_issue: No such issue");
    assert!(
        m.tools(&server, &SignIn::Bearer("wrong".into()))
            .await
            .is_err()
    );

    // Each call is a session of its own: every request after its
    // initialize carries the session the server gave.
    let seen = seen.lock().unwrap();
    assert_eq!(seen.iter().filter(|s| *s == "initialize -").count(), 3);
    assert!(
        seen.iter()
            .filter(|s| !s.starts_with("initialize"))
            .all(|s| s.ends_with(" s-1")),
        "{seen:?}"
    );
}

/// RFC 0071: a server that takes a key in a header of its own. A refused
/// key, 401 or 403, needs a person to give it again; a name HTTP or MCP
/// sets itself, or a value no header carries, is refused before anything
/// is sent.
#[tokio::test]
async fn a_server_signed_in_with_a_header_is_called() {
    let (base, _) = stand_in().await;
    let server = format!("{base}/mcp");
    let m = Mcp::new("test").unwrap().reaching_this_machine();
    let keyed = SignIn::Headers(vec![("X-API-Key".into(), KEY.into())]);
    let tools = m.tools(&server, &keyed).await.unwrap();
    assert_eq!(tools.len(), 3);
    let made = m
        .call(&server, &keyed, "create_issue", &json!({ "title": "Key" }))
        .await
        .unwrap();
    assert_eq!(made, json!({ "text": "Created \"Key\"" }));

    let wrong = SignIn::Headers(vec![("X-API-Key".into(), "nope".into())]);
    let why = m.tools(&server, &wrong).await.unwrap_err();
    assert!(why.contains("sign in again"), "{why}");
    assert!(!why.contains("nope"), "{why}");

    for name in ["Host", "mcp-session-id", "X Key", ""] {
        let bad = SignIn::Headers(vec![(name.into(), KEY.into())]);
        assert!(m.tools(&server, &bad).await.is_err(), "{name:?}");
    }
    let broken = SignIn::Headers(vec![("X-API-Key".into(), "a\r\nX-Other: b".into())]);
    let why = m.tools(&server, &broken).await.unwrap_err();
    assert!(!why.contains("X-Other"), "{why}");
}
