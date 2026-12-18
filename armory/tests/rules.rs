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

#[tokio::test]
async fn a_path_the_manifest_ends_with_a_slash_keeps_it_and_a_value_is_never_empty() {
    let (addr, seen) = server(None).await;
    let engine = Engine::new(Http::new("armory-test"));
    let m = manifest(
        r#"
[[action]]
name = "issue"
about = "Get an issue"
description = "Gets an issue."
level = "read"
input = { type = "object", properties = { id = { type = "string" } }, required = ["id"] }
request = { method = "GET", path = "/issues/{{input.id}}/" }
"#,
    );
    let bearer = provider("kind = \"bearer\"");
    engine
        .perform(
            &m,
            &bearer,
            "issue",
            &json!({ "id": "7" }),
            &settings(&addr),
            KEY,
        )
        .await
        .unwrap();
    assert_eq!(seen.lock().unwrap()[0]["path"], "/issues/7/");
    let e = engine
        .perform(
            &m,
            &bearer,
            "issue",
            &json!({ "id": "" }),
            &settings(&addr),
            KEY,
        )
        .await
        .unwrap_err();
    assert!(e.contains("empty or relative"), "{e}");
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

/// Google Drive's manifest from the catalogue, its base a stand-in here.
fn drive_at(addr: &str) -> (Manifest, Provider) {
    let e = agent_armory::catalog::find("google_drive").unwrap();
    let mut m = e.manifest.clone();
    m.connector.base = addr.to_string();
    (m, e.provider.clone())
}

/// A stand-in for Drive's uploads and changes, keeping each upload's
/// content type and body.
async fn drive() -> (String, Arc<Mutex<Vec<(String, Vec<u8>)>>>) {
    use axum::extract::Query;
    use axum::routing::{get, post};
    use std::collections::HashMap;
    let uploads = Arc::new(Mutex::new(Vec::new()));
    let kept = uploads.clone();
    let app = axum::Router::new()
        .route(
            "/upload/drive/v3/files",
            post(
                move |Query(q): Query<HashMap<String, String>>,
                      headers: HeaderMap,
                      body: axum::body::Bytes| {
                    let kept = kept.clone();
                    async move {
                        assert_eq!(q["uploadType"], "multipart");
                        assert_eq!(headers["authorization"], format!("Bearer {KEY}"));
                        let t = headers["content-type"].to_str().unwrap().to_string();
                        kept.lock().unwrap().push((t, body.to_vec()));
                        axum::Json(json!({ "id": "f1", "name": "fal-1.png",
                            "webViewLink": "https://drive.example/f1", "kind": "drive#file" }))
                    }
                },
            ),
        )
        .route(
            "/drive/v3/changes/startPageToken",
            get(|| async { axum::Json(json!({ "startPageToken": "t1" })) }),
        )
        .route(
            "/drive/v3/changes",
            get(|Query(q): Query<HashMap<String, String>>| async move {
                let change = |id: &str, name: &str| {
                    json!({ "fileId": id, "removed": false, "file": { "name": name,
                        "mimeType": "text/markdown", "parents": ["fold-1"],
                        "modifiedTime": "2026-11-06T20:00:00Z", "trashed": false,
                        "lastModifyingUser": { "me": true } } })
                };
                axum::Json(match q["pageToken"].as_str() {
                    "t1" => {
                        json!({ "changes": [change("a", "pricing.md")], "nextPageToken": "p2" })
                    }
                    "p2" => json!({ "changes": [change("b", "brand.md"),
                        { "fileId": "c", "removed": true }], "newStartPageToken": "t2" }),
                    "t2" => json!({ "changes": [], "newStartPageToken": "t2" }),
                    _ => json!({ "changes": [], "nextPageToken": q["pageToken"] }),
                })
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (addr, uploads)
}

/// RFC 0019 step 2: a file is saved into a Drive folder as Drive's
/// multipart upload, its metadata naming the folder, its bytes as they
/// were; the agent is answered the saved file's id, name and address.
#[tokio::test]
async fn a_file_is_saved_into_a_drive_folder() {
    let (addr, uploads) = drive().await;
    let (m, google) = drive_at(&addr);
    let engine = Engine::new(Http::new("armory-test")).reaching_this_machine();
    let folder = Map::from_iter([("folder".to_string(), json!("fold-1"))]);
    let file = agent_armory::engine::File {
        content_type: "image/png".into(),
        bytes: b"\x89PNG not really".to_vec(),
    };
    let saved = engine
        .save(&m, &google, &folder, KEY, "fal-1.png", &file)
        .await
        .unwrap();
    assert_eq!(
        saved,
        json!({ "id": "f1", "name": "fal-1.png", "webViewLink": "https://drive.example/f1" })
    );
    let (content_type, body) = uploads.lock().unwrap()[0].clone();
    let boundary = content_type
        .strip_prefix("multipart/related; boundary=")
        .unwrap();
    let text = String::from_utf8_lossy(&body);
    assert!(text.starts_with(&format!("--{boundary}\r\n")), "{text}");
    assert!(
        text.contains(r#"{"mimeType":"image/png","name":"fal-1.png","parents":["fold-1"]}"#),
        "{text}"
    );
    assert!(
        text.contains("Content-Type: image/png\r\n\r\n\u{FFFD}PNG not really\r\n"),
        "{text}"
    );
    assert!(text.ends_with(&format!("--{boundary}--\r\n")), "{text}");

    // Without a folder nothing is sent.
    let none = engine
        .save(&m, &google, &Map::new(), KEY, "fal-2.png", &file)
        .await;
    assert!(none.unwrap_err().contains("folder set"));
    assert_eq!(uploads.lock().unwrap().len(), 1);
}

/// A boundary is never in what it separates.
#[test]
fn a_boundary_is_found_in_neither_part() {
    use agent_armory::engine::{Media, multipart_related};
    let taken = b"--agentfellows-part-0000000000000000 inside";
    let (boundary, _) = multipart_related(
        &json!({ "name": "a" }),
        Media {
            content_type: "text/plain",
            bytes: taken,
        },
    );
    assert_eq!(boundary, "agentfellows-part-0000000000000001");
}

/// RFC 0020: changes are listed from a token, across pages, each kept as
/// the manifest says, with the token for next time; asked again with it,
/// nothing changed is one empty answer.
#[tokio::test]
async fn changes_are_listed_since_a_token() {
    let (addr, _) = drive().await;
    let (m, google) = drive_at(&addr);
    let engine = Engine::new(Http::new("armory-test")).reaching_this_machine();
    let begun = engine
        .changes(&m, &google, &Map::new(), KEY, None)
        .await
        .unwrap();
    assert_eq!(begun.token, "t1");
    assert!(begun.changes.is_empty());
    let changed = engine
        .changes(&m, &google, &Map::new(), KEY, Some(&begun.token))
        .await
        .unwrap();
    assert_eq!(changed.token, "t2");
    let names: Vec<&Value> = changed.changes.iter().map(|c| &c["name"]).collect();
    assert_eq!(
        names,
        [&json!("pricing.md"), &json!("brand.md"), &Value::Null]
    );
    assert_eq!(changed.changes[0]["parents"], json!(["fold-1"]));
    assert_eq!(changed.changes[0]["by_me"], json!(true));
    assert_eq!(changed.changes[2]["removed"], json!(true));
    let quiet = engine
        .changes(&m, &google, &Map::new(), KEY, Some("t2"))
        .await
        .unwrap();
    assert_eq!((quiet.changes.len(), quiet.token.as_str()), (0, "t2"));
    // A listing that never ends is refused, not followed for ever.
    let endless = engine
        .changes(&m, &google, &Map::new(), KEY, Some("loop"))
        .await
        .unwrap_err();
    assert!(endless.contains("more than 20 pages"), "{endless}");
}

/// What a manifest may say about saving and changes.
#[test]
fn saving_and_changes_are_checked() {
    let google = agent_armory::catalog::find("google_drive")
        .unwrap()
        .provider
        .clone();
    let base = agent_armory::catalog::find("google_drive")
        .unwrap()
        .manifest
        .clone();
    let mut m = base.clone();
    m.connector.saves.as_mut().unwrap().request.json = None;
    assert!(
        m.check(&google)
            .iter()
            .any(|p| p.contains("metadata as JSON")),
        "{:?}",
        m.check(&google)
    );
    let mut m = base.clone();
    m.connector.saves.as_mut().unwrap().request.path = "/upload/{{input.size}}".into();
    assert!(
        !m.check(&google).is_empty(),
        "only the file's name and type"
    );
    let mut m = base.clone();
    m.connector.changes.as_mut().unwrap().list.method = agent_armory::manifest::Method::Post;
    assert!(
        m.check(&google).iter().any(|p| p.contains("only reads")),
        "{:?}",
        m.check(&google)
    );
    let mut m = base.clone();
    m.connector.saves.as_mut().unwrap().needs = vec!["place".into()];
    assert!(m.check(&google).iter().any(|p| p.contains("needs place")));
    let mut m = base;
    m.connector.changes.as_mut().unwrap().max_pages = 0;
    assert!(
        m.check(&google)
            .iter()
            .any(|p| p.contains("1 to 100 pages"))
    );
}
