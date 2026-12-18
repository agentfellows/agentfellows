//! Finding a description by domain (control-plane RFC 0070, section 1),
//! against recorded APIs.guru listings served on this machine.

use std::collections::HashMap;
use std::sync::Arc;

use agent_armory::directory::Directory;
use agent_armory::draft::{self, Options};
use agent_armory::{Manifest, Provider, recording};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn fixture(path: &str) -> String {
    let path = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(path).expect("the fixture")
}

/// A directory at `/v2` on a free port of this machine: the recorded
/// listings, and the fixtures' descriptions at the addresses they name.
/// The desk's description is served with a licence. Answers its base.
async fn directory() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("a port");
    let base = format!("http://{}/v2", listener.local_addr().expect("its address"));
    let mut desk: Value = serde_json::from_str(&fixture("openapi/desk.json")).expect("JSON");
    desk["info"]["license"] = json!({ "name": "CC0 1.0", "url": "https://example.com/cc0" });
    let files: HashMap<String, String> = [
        (
            "/v2/desk.example.json",
            fixture("apis-guru/desk.example.json"),
        ),
        (
            "/v2/suite.example.json",
            fixture("apis-guru/suite.example.json"),
        ),
        (
            "/v2/specs/desk.example/1.4.0/openapi.json",
            desk.to_string(),
        ),
        (
            "/v2/specs/suite.example/notes/2.0.0/openapi.json",
            fixture("openapi/notes.json"),
        ),
    ]
    .into_iter()
    .map(|(path, body)| (path.to_string(), body.replace("BASE", &base)))
    .collect();
    let files = Arc::new(files);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let files = Arc::clone(&files);
            tokio::spawn(async move {
                // One GET a connection: its first line names the path.
                let mut head = vec![0; 8192];
                let n = stream.read(&mut head).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&head[..n]);
                let path = head.split_whitespace().nth(1).unwrap_or("/");
                let (status, body) = match files.get(path) {
                    Some(b) => ("200 OK", b.as_str()),
                    None => ("404 Not Found", "<html>not here</html>"),
                };
                let reply = format!(
                    "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(reply.as_bytes()).await;
            });
        }
    });
    base
}

#[tokio::test]
async fn a_domain_with_one_api_is_drafted_with_its_source_and_licence() {
    let d = Directory::at(&directory().await);
    let api = d.find("desk.example", None).await.expect("found");
    assert_eq!(
        (api.key.as_str(), api.title.as_str()),
        ("desk.example", "Desk API")
    );
    let description = d.description(&api).await.expect("its description");
    let drafted = draft::draft(
        &description,
        &Options {
            source: Some(api.url.clone()),
            ..Options::default()
        },
    )
    .await
    .expect("a draft");
    assert!(
        drafted
            .connector_toml
            .contains(&format!("# The description: {}\n", api.url)),
        "{}",
        drafted.connector_toml
    );
    assert!(
        drafted
            .connector_toml
            .contains("# Its licence: CC0 1.0, https://example.com/cc0\n")
    );
    let m = Manifest::parse(&drafted.connector_toml).expect("a connector file");
    let p = Provider::parse(&drafted.provider_toml).expect("a provider file");
    assert!(m.check(&p).is_empty());
    assert!(recording::run(&m, &p).await.is_empty());
}

#[tokio::test]
async fn a_domain_with_several_apis_needs_one_named() {
    let d = Directory::at(&directory().await);
    let several = d.find("suite.example", None).await.unwrap_err();
    assert!(
        several.contains("lists 4 APIs; name one with --api: calendar, elsewhere, legacy, notes"),
        "{several}"
    );
    let notes = d.find("suite.example", Some("notes")).await.expect("notes");
    let description = d.description(&notes).await.expect("its description");
    assert_eq!(description["info"]["title"], "Notes");

    // Swagger 2 is not drafted, and a description outside the directory
    // is not fetched.
    let legacy = d
        .find("suite.example", Some("legacy"))
        .await
        .expect("listed");
    let refused = d.description(&legacy).await.unwrap_err();
    assert!(refused.contains("Swagger 2.0 only"), "{refused}");
    let elsewhere = d
        .find("suite.example", Some("suite.example:elsewhere"))
        .await
        .expect("listed");
    let refused = d.description(&elsewhere).await.unwrap_err();
    assert!(refused.contains("outside the directory"), "{refused}");
}

#[tokio::test]
async fn a_domain_the_directory_does_not_list_is_said_so() {
    let d = Directory::at(&directory().await);
    let missing = d.find("nothing.example", None).await.unwrap_err();
    assert_eq!(missing, "APIs.guru lists no API for nothing.example");
    let not_a_domain = d.find("desk.json", None).await.unwrap_err();
    assert!(not_a_domain.contains("not a domain"), "{not_a_domain}");
}
