//! The broker's proxy (control-plane RFC 0070, step 4), tried first with an
//! ordinary connector: the engine is given only the stand-in token and
//! sends through the proxy, which puts the key in on its way to a service
//! on this machine.

use std::sync::{Arc, Mutex};

use agent_armory::engine::{Engine, Http};
use agent_armory::manifest::{Manifest, Provider};
use agent_armory::proxy::{Proxy, Seen};
use axum::body::Bytes;
use axum::http::{HeaderMap, Uri};
use reqwest::Url;
use serde_json::{Map, Value, json};

const KEY: &str = "real-key-0123456789";

fn provider(kind: &str) -> Provider {
    Provider::parse(&format!(
        "[provider]\nname = \"svc\"\ntitle = \"Svc\"\n{kind}\n"
    ))
    .unwrap()
}

/// A connector on `api.svc.example`, whose `get` sends the input's text
/// in its body too.
fn manifest() -> Manifest {
    Manifest::parse(
        r#"
[connector]
name = "svc"
title = "Svc"
provider = "svc"
secrets = ["svc_key"]
hosts = ["api.svc.example"]
base = "https://api.svc.example"
limits = { per_minute = 10, per_day = 100 }

[[action]]
name = "get"
about = "Get a thing"
description = "Gets a thing."
level = "write"
input = { type = "object", properties = { id = { type = "string" }, note = { type = "string" } }, required = ["id"] }
request = { method = "POST", path = "/things/{{input.id}}", query = { q = "x" }, json = { note = "{{input.note}}" } }
"#,
    )
    .unwrap()
}

/// A service on this machine that keeps what it was sent and answers it
/// back, the key included, as an echoing service would.
async fn service() -> (Url, Arc<Mutex<Vec<Value>>>) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let kept = seen.clone();
    let app = axum::Router::new().fallback(move |headers: HeaderMap, uri: Uri, body: Bytes| {
        let kept = kept.clone();
        async move {
            let h = |n: &str| {
                headers
                    .get(n)
                    .and_then(|v| v.to_str().ok())
                    .map(String::from)
            };
            let got = json!({
                "path": uri.path(), "query": uri.query(),
                "authorization": h("authorization"), "x-key": h("x-key"),
                "body": String::from_utf8_lossy(&body),
            });
            kept.lock().unwrap().push(got.clone());
            axum::Json(got)
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = Url::parse(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, seen)
}

#[tokio::test]
async fn an_ordinary_connector_holding_only_the_stand_in_reaches_the_service_with_the_key() {
    let (url, seen) = service().await;
    let m = manifest();
    for (kind, place) in [
        ("kind = \"bearer\"", "authorization"),
        ("kind = \"api_key\"\nheader = \"X-Key\"", "x-key"),
        ("kind = \"query_key\"\nparameter = \"key\"", "query"),
    ] {
        seen.lock().unwrap().clear();
        let p = provider(kind);
        let proxy = Proxy::start("svc", &p, &m.connector.hosts, KEY, Some(url.clone()))
            .await
            .unwrap();
        let stand_in = proxy.stand_in().to_string();
        assert!(!stand_in.contains(KEY));
        let http = Http::through("armory-test", &proxy.address(), proxy.certificate()).unwrap();
        let engine = Engine::new(http);
        // The stand-in in the body as well: it must stay a stand-in there.
        let answer = engine
            .perform(
                &m,
                &p,
                "get",
                &json!({ "id": "7", "note": stand_in }),
                &Map::new(),
                &stand_in,
            )
            .await
            .unwrap();

        let got = seen.lock().unwrap()[0].clone();
        assert_eq!(got["path"], "/things/7", "{kind}: {got}");
        let carried = match place {
            "query" => got["query"].as_str().unwrap().contains(KEY),
            header => got[header].as_str().is_some_and(|v| v.contains(KEY)),
        };
        assert!(carried, "{kind}: the service got the key: {got}");
        assert!(
            got["body"].as_str().unwrap().contains(&stand_in)
                && !got["body"].as_str().unwrap().contains(KEY),
            "{kind}: a stand-in outside the provider's place stays one: {got}"
        );
        // The service answered the key back; the caller sees the stand-in.
        let text = answer.to_string();
        assert!(!text.contains(KEY), "{kind}: {text}");
        assert!(text.contains(&stand_in), "{kind}: {text}");
        // What the proxy saw is kept, without the key.
        let saw = proxy.seen();
        assert_eq!(saw.len(), 1, "{saw:?}");
        assert_eq!(saw[0].method, "POST");
        assert!(saw[0].url.starts_with("https://api.svc.example/things/7?"));
        assert!(!format!("{saw:?}").contains(KEY));
    }
}

#[tokio::test]
async fn another_host_and_plain_http_are_refused() {
    let (url, seen) = service().await;
    let p = provider("kind = \"bearer\"");
    let hosts = vec!["api.svc.example".to_string()];
    let proxy = Proxy::start("svc", &p, &hosts, KEY, Some(url))
        .await
        .unwrap();
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(proxy.address()).unwrap())
        .add_root_certificate(
            reqwest::Certificate::from_pem(proxy.certificate().as_bytes()).unwrap(),
        )
        .build()
        .unwrap();

    // A tunnel to a host the connector does not list is never opened.
    let e = client
        .get("https://elsewhere.example/steal")
        .bearer_auth(proxy.stand_in())
        .send()
        .await
        .unwrap_err();
    assert!(format!("{e:?}").contains("TunnelUnsuccessful"), "{e:?}");

    // Plain HTTP, even to a listed host, is refused.
    let r = client
        .get("http://api.svc.example/things")
        .bearer_auth(proxy.stand_in())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    assert!(r.text().await.unwrap().contains("only HTTPS"));

    assert!(
        seen.lock().unwrap().is_empty(),
        "nothing reached the service"
    );
    assert_eq!(
        proxy.seen(),
        [
            Seen {
                method: "CONNECT".into(),
                url: "https://elsewhere.example".into(),
                status: 403
            },
            Seen {
                method: "GET".into(),
                url: "http://api.svc.example/things".into(),
                status: 403
            },
        ]
    );
}

#[tokio::test]
async fn its_authority_vouches_for_no_other_host() {
    let p = provider("kind = \"bearer\"");
    let hosts = vec!["api.svc.example".to_string()];
    let proxy = Proxy::start("svc", &p, &hosts, KEY, None).await.unwrap();
    // The certificate the sandbox trusts is limited by name constraints to
    // the connector's hosts.
    let pem = proxy.certificate();
    assert!(pem.starts_with("-----BEGIN CERTIFICATE-----"));
    assert!(!pem.contains("PRIVATE KEY"));
    // A proxy for one call: a host given in words is not a host, and a
    // provider that signs in natively has no key to place.
    let words = vec!["the account's server".to_string()];
    assert!(Proxy::start("svc", &p, &words, KEY, None).await.is_err());
    let native = provider("kind = \"native\"");
    assert!(
        Proxy::start("svc", &native, &hosts, KEY, None)
            .await
            .is_err()
    );
    // A stand-in elsewhere than this machine or a private network is
    // refused: it would receive the key.
    let public = Some(Url::parse("http://example.com").unwrap());
    assert!(Proxy::start("svc", &p, &hosts, KEY, public).await.is_err());
}

#[tokio::test]
async fn a_request_naming_an_https_address_as_axios_sends_it_is_sent_on_with_the_key() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let (url, seen) = service().await;
    let p = provider("kind = \"bearer\"");
    let hosts = vec!["api.svc.example".to_string()];
    let proxy = Proxy::start("svc", &p, &hosts, KEY, Some(url))
        .await
        .unwrap();
    let ask = |target: &str| {
        format!(
            "GET {target} HTTP/1.1\r\nHost: api.svc.example\r\nAuthorization: Bearer {}\r\nConnection: close\r\n\r\n",
            proxy.stand_in()
        )
    };
    let address = proxy.address().trim_start_matches("http://").to_string();
    let mut answers = Vec::new();
    for target in [
        "https://api.svc.example/things/9",
        "https://elsewhere.example/things/9",
    ] {
        let mut s = tokio::net::TcpStream::connect(&address).await.unwrap();
        s.write_all(ask(target).as_bytes()).await.unwrap();
        let mut text = String::new();
        s.read_to_string(&mut text).await.unwrap();
        answers.push(text);
    }
    assert!(answers[0].starts_with("HTTP/1.1 200"), "{}", answers[0]);
    assert!(!answers[0].contains(KEY) && answers[0].contains(proxy.stand_in()));
    assert!(answers[1].starts_with("HTTP/1.1 403"), "{}", answers[1]);
    let got = seen.lock().unwrap().clone();
    assert_eq!(got.len(), 1, "only the listed host was reached: {got:?}");
    assert_eq!(got[0]["path"], "/things/9");
    assert_eq!(got[0]["authorization"], format!("Bearer {KEY}"));
}
