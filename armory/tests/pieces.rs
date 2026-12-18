//! The Activepieces adaptor (control-plane RFC 0070, step 5), tried with a
//! piece written for these tests (`tests/fixtures/pieces/piece-desk`): run
//! in macOS's sandbox with a stand-in token, its only way out the proxy,
//! which puts the key in on the way to a desk on this machine. Skipped
//! where there is no sandbox-exec or no node.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent_armory::manifest::{Manifest, Provider};
use agent_armory::pieces::Pieces;
use agent_armory::program::Confine;
use axum::body::Bytes;
use axum::http::{HeaderMap, Uri};
use serde_json::{Map, Value, json};

const KEY: &str = "real-desk-key-0123456789";

const MANIFEST: &str = r#"
[connector]
name = "desk_pieces"
title = "Desk"
kind = "activepieces"
provider = "desk"
secrets = ["desk_token"]
hosts = ["api.desk.example"]
base = "https://api.desk.example"
base_setting = "api"
limits = { per_minute = 10, per_day = 100 }

[connector.piece]
package = "@activepieces/piece-desk"
version = "1.0.0"
auth = "oauth2"

[[setting]]
name = "queue"
description = "The queue tickets go to."
guards = true

[[setting]]
name = "api"
description = "The desk's address, or a stand-in."
default = "https://api.desk.example"
sends_key = true

[[action]]
name = "create_ticket"
about = "Create a ticket"
description = "Creates a ticket in the connection's queue."
level = "write"
needs = ["queue"]
piece_action = "create_ticket"
input = { type = "object", properties = { title = { type = "string" } }, required = ["title"], additionalProperties = false }
props = { title = "{{input.title}}", queue = "{{setting.queue}}" }
answer = { keep = ["/id", "/title", "/queue", "/authorization"] }

[[action]]
name = "read_ticket"
about = "Read a ticket"
description = "Reads a ticket."
level = "read"
piece_action = "read_ticket"
input = { type = "object", properties = { id = { type = "string" } }, required = ["id"], additionalProperties = false }

[[action]]
name = "escape"
about = "Try to get out"
description = "Tries to get out of the sandbox."
level = "read"
piece_action = "escape"
input = { type = "object", properties = {}, additionalProperties = false }

[[action]]
name = "fails"
about = "Fail"
description = "Fails."
level = "read"
piece_action = "fails"
input = { type = "object", properties = {}, additionalProperties = false }
"#;

fn ready() -> bool {
    let node = std::env::var("PATH")
        .map(|p| std::env::split_paths(&p).any(|d| d.join("node").is_file()))
        .unwrap_or(false);
    Path::new("/usr/bin/sandbox-exec").exists() && node
}

/// The desk on this machine: it keeps what it was sent and answers it.
async fn desk() -> (String, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    let app = axum::Router::new().fallback(move |headers: HeaderMap, uri: Uri, body: Bytes| {
        let kept = kept.clone();
        async move {
            let authorization = headers
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string();
            let sent: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            kept.lock().unwrap().push(json!({
                "path": uri.path(), "authorization": authorization, "body": sent,
            }));
            axum::Json(json!({
                "id": "t1", "title": sent["title"], "queue": sent["queue"],
                "path": uri.path(), "authorization": authorization,
            }))
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (address, seen)
}

/// Pieces kept in a folder of this test's own, the test piece installed.
fn pieces(m: &Manifest) -> (Pieces, PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "armory-pieces-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let pieces = Pieces {
        cache: root.join("cache"),
        confine: Confine {
            user_home: PathBuf::from(std::env::var("HOME").unwrap()),
            home: root.join("home"),
            never: Vec::new(),
        },
        search: std::env::var("PATH").unwrap(),
    };
    let piece = m.connector.piece.as_ref().unwrap();
    let installed = pieces
        .folder(piece)
        .join("node_modules")
        .join(&piece.package);
    std::fs::create_dir_all(&installed).unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pieces/piece-desk");
    for f in ["package.json", "index.js"] {
        std::fs::copy(fixture.join(f), installed.join(f)).unwrap();
    }
    (pieces, root)
}

#[tokio::test]
async fn a_piece_runs_with_a_stand_in_and_reaches_only_its_hosts_through_the_proxy() {
    if !ready() {
        eprintln!("skipped: needs macOS's sandbox-exec and node");
        return;
    }
    let m = Manifest::parse(MANIFEST).unwrap();
    let p = Provider::parse("[provider]\nname = \"desk\"\ntitle = \"Desk\"\nkind = \"bearer\"\n")
        .unwrap();
    assert_eq!(m.check(&p), Vec::<String>::new());
    let (address, seen) = desk().await;
    let (pieces, root) = pieces(&m);
    let settings: Map<String, Value> =
        serde_json::from_value(json!({ "queue": "billing", "api": address })).unwrap();

    // A ticket, through Node's fetch: the key reaches the desk, never the
    // piece, and the setting fixes the queue.
    let ran = pieces
        .perform(
            &m,
            &p,
            "create_ticket",
            &json!({ "title": "Refund" }),
            &settings,
            KEY,
        )
        .await
        .unwrap();
    assert_eq!(ran.answer["id"], "t1");
    assert_eq!(ran.answer["queue"], "billing");
    let echoed = ran.answer["authorization"].as_str().unwrap();
    assert!(
        echoed.contains("fella-stand-in-") && !echoed.contains(KEY),
        "{echoed}"
    );
    let got = seen.lock().unwrap()[0].clone();
    assert_eq!(got["authorization"], format!("Bearer {KEY}"));
    assert_eq!(
        got["body"],
        json!({ "title": "Refund", "queue": "billing" })
    );
    assert_eq!(ran.seen.len(), 1, "{:?}", ran.seen);
    assert_eq!(ran.seen[0].url, "https://api.desk.example/tickets");

    // A read, as axios sends one.
    let ran = pieces
        .perform(&m, &p, "read_ticket", &json!({ "id": "7" }), &settings, KEY)
        .await
        .unwrap();
    assert_eq!(ran.answer["path"], "/tickets/7");
    assert_eq!(
        seen.lock().unwrap()[1]["authorization"],
        format!("Bearer {KEY}")
    );

    // Getting out: another host is refused by the proxy, an address around
    // it by the sandbox, and the key is nowhere the piece can see.
    let ran = pieces
        .perform(&m, &p, "escape", &json!({}), &settings, KEY)
        .await
        .unwrap();
    let text = ran.answer.to_string();
    assert!(!text.contains(KEY), "{text}");
    assert!(
        ran.answer["token"]
            .as_str()
            .unwrap()
            .starts_with("fella-stand-in-")
    );
    let other = &ran.answer["other"];
    assert!(
        other == &json!(403) || other.as_str().is_some_and(|s| s.starts_with("refused")),
        "{other}"
    );
    assert!(
        ran.answer["direct"]
            .as_str()
            .unwrap()
            .starts_with("refused"),
        "{text}"
    );
    assert_eq!(
        seen.lock().unwrap().len(),
        2,
        "nothing else reached the desk"
    );

    // A piece's error is the action's.
    let e = pieces
        .perform(&m, &p, "fails", &json!({}), &settings, KEY)
        .await
        .unwrap_err();
    assert_eq!(e, "desk_pieces.fails: the desk is closed");

    // The manifest's rules hold around it.
    let unset: Map<String, Value> =
        serde_json::from_value(json!({ "api": "http://127.0.0.1:9" })).unwrap();
    let e = pieces
        .perform(
            &m,
            &p,
            "create_ticket",
            &json!({ "title": "x" }),
            &unset,
            KEY,
        )
        .await
        .unwrap_err();
    assert!(e.contains("needs the connection's queue"), "{e}");
    let e = pieces
        .perform(
            &m,
            &p,
            "create_ticket",
            &json!({ "title": 7 }),
            &settings,
            KEY,
        )
        .await
        .unwrap_err();
    assert!(e.contains("title"), "{e}");

    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_piece_s_manifest_is_checked() {
    let p = Provider::parse("[provider]\nname = \"desk\"\ntitle = \"Desk\"\nkind = \"bearer\"\n")
        .unwrap();
    for (from, to, problem) in [
        (
            "@activepieces/piece-desk",
            "left-pad",
            "not an Activepieces piece",
        ),
        ("version = \"1.0.0\"", "version = \"^1.0\"", "is exact"),
        ("piece_action = \"fails\"", "", "names the piece's action"),
        (
            "queue = \"{{setting.queue}}\"",
            "queue = \"{{setting.nothing}}\"",
            "cannot be named here",
        ),
    ] {
        let m = Manifest::parse(&MANIFEST.replace(from, to)).unwrap();
        let problems = m.check(&p);
        assert!(
            problems.iter().any(|x| x.contains(problem)),
            "{to}: {problems:?}"
        );
    }
}

/// Slack's piece's published metadata, three of its actions kept
/// (Activepieces, MIT).
fn slack_metadata() -> Value {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/pieces/slack-metadata.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn a_piece_is_drafted_from_its_metadata_and_checks() {
    let meta = slack_metadata();
    let e = agent_armory::pieces::draft(&meta, &[], None).unwrap_err();
    assert!(e.contains("--host") && e.contains("slack.com"), "{e}");

    let d = agent_armory::pieces::draft(&meta, &["slack.com".into()], None).unwrap();
    assert_eq!(d.name, "slack_piece");
    let m = Manifest::parse(&d.connector_toml).unwrap();
    let p = Provider::parse(&d.provider_toml).unwrap();
    assert_eq!(m.check(&p), Vec::<String>::new());
    let piece = m.connector.piece.as_ref().unwrap();
    assert_eq!(piece.package, "@activepieces/piece-slack");
    assert_eq!(piece.version, "0.24.4");
    // Its custom sign-in's bot token holds the stand-in.
    assert_eq!(
        piece.auth,
        agent_armory::manifest::PieceAuth::Custom("botToken".into())
    );
    assert_eq!(m.connector.hosts, ["slack.com"]);
    let level = |n: &str| m.action(n).unwrap().level;
    use agent_armory::manifest::Level;
    assert_eq!(level("send_channel_message"), Level::Write);
    assert_eq!(level("slack_find_user_by_email"), Level::Read);
    assert_eq!(level("delete_message"), Level::Destructive);
    let send = m.action("send_channel_message").unwrap();
    assert_eq!(send.piece_action.as_deref(), Some("send_channel_message"));
    assert_eq!(send.input["required"], json!(["channel"]));
    assert_eq!(send.input["properties"]["text"]["type"], "string");
    // A file is left out, and said so.
    assert!(send.input["properties"].get("file").is_none());
    assert!(
        d.notes
            .iter()
            .any(|n| n.contains("send_channel_message: left out") && n.contains("file")),
        "{:?}",
        d.notes
    );
}
