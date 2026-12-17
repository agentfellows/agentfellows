//! A drafted connector tried end to end against a stand-in (control-plane
//! RFC 0059, step 2): the stand-in answers from the same API description,
//! the connection's `api` setting points at it, and the real HTTP engine
//! performs each action.

use std::sync::Arc;

use agent_armory::draft::{self, Options};
use agent_armory::engine::{Engine, Http};
use agent_armory::manifest::{Manifest, Provider};
use agent_armory::stand_in::{self, StandIn};
use serde_json::{Map, Value, json};
use tokio::net::TcpListener;

fn fixture(name: &str) -> Value {
    let path = format!(
        "{}/tests/fixtures/openapi/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("the fixture")).expect("JSON")
}

/// Starts a stand-in for `description` on a free port of this machine,
/// and answers its address.
async fn start(description: &Value) -> String {
    let s = Arc::new(StandIn::new(description).expect("a stand-in"));
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let address = format!("http://{}", listener.local_addr().expect("its address"));
    tokio::spawn(stand_in::serve(s, listener));
    address
}

#[tokio::test]
async fn every_drafted_action_works_against_the_stand_in() {
    for name in ["desk", "notes", "calendar"] {
        let description = fixture(name);
        let d = draft::draft(&description, &Options::default())
            .await
            .expect("a draft");
        let m = Manifest::parse(&d.connector_toml).expect("a connector file");
        let p = Provider::parse(&d.provider_toml).expect("a provider file");
        let address = start(&description).await;
        // What a person sets on the connection: the stand-in's address in
        // place of the service's.
        let mut settings = Map::new();
        settings.insert("api".into(), json!(address));
        let engine = Engine::new(Http::new("armory-tests"));
        assert!(!m.tests.is_empty());
        for t in &m.tests {
            let got = engine
                .perform(&m, &p, &t.action, &t.input, &settings, "any-key")
                .await
                .unwrap_or_else(|e| panic!("{name}.{}: {e}", t.action));
            assert_eq!(got, t.expect, "{name}.{}", t.action);
        }
    }
}

#[tokio::test]
async fn a_request_of_the_wrong_shape_gets_a_clear_error() {
    let s = StandIn::new(&fixture("desk")).expect("a stand-in");
    let reply = |method: &str, target: &str, body: &str| s.answer(method, target, body.as_bytes());

    let no_body = reply("POST", "/tickets/t1/replies", "");
    assert_eq!(no_body.status, 400);
    assert_eq!(
        no_body
            .body
            .as_ref()
            .and_then(|b| b.pointer("/error/message")),
        Some(&json!("a JSON body is required"))
    );
    let missing = reply("POST", "/tickets/t1/replies", r#"{"internal": true}"#);
    assert_eq!(missing.status, 400);
    assert!(format!("{:?}", missing.body).contains("body is required"));
    let wrong_type = reply("POST", "/tickets/t1/replies", r#"{"body": 7}"#);
    assert_eq!(wrong_type.status, 400);
    assert!(format!("{:?}", wrong_type.body).contains("not a string"));

    assert_eq!(reply("PUT", "/tickets/t1", "").status, 405);
    assert_eq!(reply("GET", "/nowhere", "").status, 404);
    assert_eq!(reply("DELETE", "/tickets/t1", "").status, 204);
    assert_eq!(reply("DELETE", "/tickets/t1", "").body, None);

    // A reply sent: its status is the description's own.
    let sent = reply("POST", "/tickets/t1/replies", r#"{"body": "On its way."}"#);
    assert_eq!(sent.status, 201);
    assert_eq!(
        sent.body,
        Some(json!({ "id": "r9", "sent_at": "2026-11-12T09:00:00Z" }))
    );

    // A list says there is no more, so a connector reads one page.
    let list = reply("GET", "/tickets?status=open", "");
    assert_eq!(
        list.body.as_ref().and_then(|b| b.get("has_more")),
        Some(&json!(false))
    );
}

#[tokio::test]
async fn types_and_required_query_parameters_are_checked() {
    let notes = StandIn::new(&fixture("notes")).expect("a stand-in");
    assert_eq!(
        notes
            .answer("PATCH", "/notes/abc", br#"{"pinned": true}"#)
            .status,
        400
    );
    assert_eq!(
        notes
            .answer("PATCH", "/notes/12", br#"{"pinned": true}"#)
            .status,
        200
    );
    // allOf's required parts are required.
    assert_eq!(
        notes.answer("POST", "/notes", br#"{"text": "x"}"#).status,
        400
    );

    let calendar = StandIn::new(&fixture("calendar")).expect("a stand-in");
    let without = calendar.answer("GET", "/events", b"");
    assert_eq!(without.status, 400);
    assert!(format!("{:?}", without.body).contains("from is required"));
    assert_eq!(
        calendar
            .answer("GET", "/events?from=2026-12-01", b"")
            .status,
        200
    );
}
