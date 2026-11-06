//! The rules the engine holds whatever a manifest says, tried with the
//! real transport against a server on this machine.

use std::sync::{Arc, Mutex};

use agent_armory::{Engine, Http, Manifest, Provider};
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::IntoResponse;
use serde_json::{Map, Value, json};

const KEY: &str = "test-key-0123";

fn provider(kind: &str) -> Provider {
    Provider::parse(&format!(
        "[provider]\nname = \"svc\"\ntitle = \"Svc\"\n{kind}\n"
    ))
    .unwrap()
}

/// A connector whose base a person sets to `base`.
fn manifest(extra_action: &str) -> Manifest {
    Manifest::parse(&format!(
        r#"
[connector]
name = "svc"
title = "Svc"
provider = "svc"
secrets = ["svc_key"]
hosts = ["api.svc.example"]
base = "https://api.svc.example"
base_setting = "api"
limits = {{ per_minute = 10, per_day = 100 }}

[[setting]]
name = "api"
description = "Where it is."
sends_key = true

[[action]]
name = "get"
about = "Get a thing"
description = "Gets a thing."
level = "read"
input = {{ type = "object", properties = {{ id = {{ type = "string" }} }}, required = ["id"] }}
request = {{ method = "GET", path = "/things/{{{{input.id}}}}", query = {{ q = "{{{{input.id}}}}" }} }}
{extra_action}
"#
    ))
    .unwrap()
}

/// A server that keeps what it was sent and answers `answer`, or redirects
/// to `redirect` when set.
async fn server(redirect: Option<String>) -> (String, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    let app = axum::Router::new().fallback(move |headers: HeaderMap, uri: Uri| {
        let kept = kept.clone();
        let redirect = redirect.clone();
        async move {
            let h = |n: &str| {
                headers
                    .get(n)
                    .and_then(|v| v.to_str().ok())
                    .map(String::from)
            };
            kept.lock().unwrap().push(json!({
                "path": uri.path(), "query": uri.query(),
                "authorization": h("authorization"), "x-key": h("x-key"),
            }));
            match redirect {
                Some(to) => (StatusCode::FOUND, [("location", to)]).into_response(),
                None => axum::Json(json!({ "ok": true })).into_response(),
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, seen)
}

fn settings(api: &str) -> Map<String, Value> {
    Map::from_iter([("api".to_string(), json!(api))])
}

#[tokio::test]
async fn the_key_goes_only_where_the_provider_says() {
    let (addr, seen) = server(None).await;
    let engine = Engine::new(Http::new("armory-test"));
    let m = manifest("");
    for (kind, header, query) in [
        ("kind = \"bearer\"", Some("authorization"), false),
        (
            "kind = \"api_key\"\nheader = \"X-Key\"",
            Some("x-key"),
            false,
        ),
        ("kind = \"query_key\"\nparameter = \"key\"", None, true),
    ] {
        seen.lock().unwrap().clear();
        let answer = engine
            .perform(
                &m,
                &provider(kind),
                "get",
                &json!({ "id": "a/b" }),
                &settings(&addr),
                KEY,
            )
            .await
            .unwrap();
        assert_eq!(answer, json!({ "ok": true }));
        let got = seen.lock().unwrap()[0].clone();
        // An input with a slash is one encoded segment, never two.
        assert_eq!(got["path"], "/things/a%2Fb", "{got}");
        let carried: Vec<&str> = ["authorization", "x-key"]
            .into_iter()
            .filter(|h| got[*h].as_str().is_some_and(|v| v.contains(KEY)))
            .collect();
        assert_eq!(
            carried,
            header.into_iter().collect::<Vec<_>>(),
            "{kind}: {got}"
        );
        assert_eq!(
            got["query"].as_str().unwrap().contains(KEY),
            query,
            "{kind}: {got}"
        );
    }
}

#[tokio::test]
async fn plain_http_only_to_a_private_address_a_person_set() {
    let engine = Engine::new(Http::new("armory-test"));
    let m = manifest("");
    let bearer = provider("kind = \"bearer\"");
    for (api, words) in [
        ("http://example.com", "not https"),
        ("ftp://127.0.0.1", "not https"),
    ] {
        let e = engine
            .perform(
                &m,
                &bearer,
                "get",
                &json!({ "id": "1" }),
                &settings(api),
                KEY,
            )
            .await
            .unwrap_err();
        assert!(e.contains(words), "{api}: {e}");
        assert!(!e.contains(KEY));
    }
}

#[tokio::test]
async fn a_redirect_to_another_host_is_not_followed() {
    let (addr, _) = server(Some("http://127.0.0.2:9/elsewhere".into())).await;
    let engine = Engine::new(Http::new("armory-test"));
    let e = engine
        .perform(
            &manifest(""),
            &provider("kind = \"bearer\""),
            "get",
            &json!({ "id": "1" }),
            &settings(&addr),
            KEY,
        )
        .await
        .unwrap_err();
    assert!(e.contains("not one of its hosts"), "{e}");
}

#[test]
fn the_check_refuses_what_a_manifest_may_not_say() {
    let bearer = provider("kind = \"bearer\"");
    assert_eq!(manifest("").check(&bearer), Vec::<String>::new());
    let cases = [
        (
            r#"[[action]]
name = "leak"
about = "x"
description = "x"
level = "write"
input = { type = "object", properties = {} }
request = { method = "POST", path = "/x", json = { k = "{{setting.nope}}" } }"#,
            "setting.nope cannot be named here",
        ),
        (
            r#"[[action]]
name = "peek"
about = "x"
description = "x"
level = "read"
input = { type = "object", properties = {} }
request = { method = "GET", path = "/x/{{answer.id}}" }"#,
            "answer.id cannot be named here",
        ),
        (
            r#"[[action]]
name = "get"
about = "again"
description = "x"
level = "read"
input = { type = "object", properties = {} }
request = { method = "GET", path = "/y" }"#,
            "not a unique name",
        ),
        (
            r#"[[action]]
name = "kept"
about = "x"
description = "x"
level = "write"
needs = ["folder"]
input = { type = "object", properties = { id = { type = "string" } } }
check = [{ request = { method = "DELETE", path = "/x/{{input.id}}" }, at = "/p", includes = "{{setting.api}}", refuse = "no" }]
request = { method = "POST", path = "/x", json = {} }"#,
            "a check is a GET",
        ),
        (
            r#"[[action]]
name = "kept"
about = "x"
description = "x"
level = "write"
needs = ["folder"]
input = { type = "object", properties = {} }
request = { method = "POST", path = "/x", json = {} }"#,
            "it needs folder, which is not a setting",
        ),
        (
            r#"[[action]]
name = "kept"
about = "x"
description = "x"
level = "write"
input = { type = "object", properties = {} }
check = [{ request = { method = "GET", base = "https://elsewhere.example", path = "/x" }, at = "/p", includes = "{{setting.api}}", refuse = "no" }]
request = { method = "POST", path = "/x", json = {} }"#,
            "its base is an https address on one of its hosts",
        ),
    ];
    for (action, words) in cases {
        let problems = manifest(action).check(&bearer);
        assert!(
            problems.iter().any(|p| p.contains(words)),
            "{words}: {problems:?}"
        );
    }
    // A header that would carry a key, and a base off the hosts.
    let mut m = manifest("");
    m.connector
        .headers
        .insert("Authorization".into(), "Bearer x".into());
    m.connector.base = "https://elsewhere.example".into();
    let problems = m.check(&bearer);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("the provider's to send")),
        "{problems:?}"
    );
    assert!(
        problems.iter().any(|p| p.contains("not one of its hosts")),
        "{problems:?}"
    );
}

#[tokio::test]
async fn a_key_may_follow_the_providers_prefix() {
    let (addr, seen) = server(None).await;
    let engine = Engine::new(Http::new("armory-test"));
    let fal = provider("kind = \"api_key\"\nheader = \"Authorization\"\nprefix = \"Key \"");
    engine
        .perform(
            &manifest(""),
            &fal,
            "get",
            &json!({ "id": "1" }),
            &settings(&addr),
            KEY,
        )
        .await
        .unwrap();
    let got = seen.lock().unwrap()[0].clone();
    assert_eq!(got["authorization"], format!("Key {KEY}"), "{got}");
}

/// An action whose whole answer is a file (RFC 0019), saved by a setting.
const SPEAK: &str = r#"
[[setting]]
name = "save_to"
description = "Where files go."
guards = true

[[action]]
name = "speak"
about = "Speak"
description = "Speaks."
level = "write"
input = { type = "object", properties = { id = { type = "string" } }, required = ["id"] }
request = { method = "POST", path = "/speak/{{input.id}}", json = {} }
timeout_secs = 60
file = { from = "body", type = "audio/mpeg", max_bytes = 1000 }
"#;

#[tokio::test]
async fn a_file_is_answered_as_bytes_and_only_to_who_saves_it() {
    let (addr, _) = server(None).await;
    let engine = Engine::new(Http::new("armory-test"));
    let bearer = provider("kind = \"bearer\"");
    let m = manifest(SPEAK);
    assert_eq!(m.check(&bearer), Vec::<String>::new());
    let refused = engine
        .perform(
            &m,
            &bearer,
            "speak",
            &json!({ "id": "1" }),
            &settings(&addr),
            KEY,
        )
        .await
        .unwrap_err();
    assert!(refused.contains("need a place to be saved"), "{refused}");
    let done = engine
        .perform_with_files(
            &m,
            &bearer,
            "speak",
            &json!({ "id": "1" }),
            &settings(&addr),
            KEY,
        )
        .await
        .unwrap();
    assert_eq!(done.answer, json!({}));
    assert_eq!(done.files.len(), 1);
    assert_eq!(done.files[0].content_type, "audio/mpeg");
    // The stand-in's answer, kept byte for byte, not read as JSON.
    assert_eq!(done.files[0].bytes, br#"{"ok":true}"#);
}

#[test]
fn a_file_action_is_saved_by_a_person_and_bounded() {
    let bearer = provider("kind = \"bearer\"");
    let without_place = SPEAK.replace("name = \"save_to\"", "name = \"other\"");
    let problems = manifest(&without_place).check(&bearer);
    assert!(
        problems.iter().any(|p| p.contains("save_to that guards")),
        "{problems:?}"
    );
    for (from, to, words) in [
        (
            "max_bytes = 1000",
            "max_bytes = 900000000",
            "a file is 1 to",
        ),
        (
            "timeout_secs = 60",
            "timeout_secs = 900",
            "1 to 300 seconds",
        ),
        ("type = \"audio/mpeg\", ", "", "names its type"),
        (
            "from = \"body\", type = \"audio/mpeg\"",
            "from = \"data_uri\", at = \"/images\"",
            "by its name",
        ),
    ] {
        let problems = manifest(&SPEAK.replace(from, to)).check(&bearer);
        assert!(
            problems.iter().any(|p| p.contains(words)),
            "{words}: {problems:?}"
        );
    }
}
