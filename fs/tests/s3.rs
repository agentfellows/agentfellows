//! A bucket as a place (RFC 0001, step 2), against a stand-in S3 on this
//! machine: the same tools as over a folder, keys kept under the place's
//! prefix, and every request signed with the key it was given.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use agent_fs::{Backend, Bucket, Error, Kind, Rel, S3};
use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::json;

/// The stand-in's keys, and every request's method and key.
#[derive(Default)]
struct Store {
    objects: BTreeMap<String, Vec<u8>>,
    seen: Vec<(String, String)>,
}

type Shared = Arc<Mutex<Store>>;

const PREFIX: &str = "team/files/";

/// A stand-in S3 holding `objects`, and a bucket on it with `secret`.
async fn stand_in(objects: &[(&str, &str)]) -> (String, Shared) {
    let store: Shared = Arc::default();
    for (k, v) in objects {
        store
            .lock()
            .unwrap()
            .objects
            .insert(k.to_string(), v.as_bytes().to_vec());
    }
    let shared = store.clone();
    let app = axum::Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let store = shared.clone();
            async move { answer(&store, method, uri, headers, body) }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{addr}"), store)
}

fn bucket(endpoint: &str, secret: &str) -> S3 {
    S3::new(Bucket {
        endpoint: endpoint.into(),
        bucket: "desk-files".into(),
        prefix: "team/files".into(),
        region: "test-region".into(),
        access_key_id: "test-id".into(),
        secret_access_key: secret.into(),
    })
    .unwrap()
}

fn rel(s: &str) -> Rel {
    Rel::parse(s).unwrap()
}

fn decoded(s: &str) -> String {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(&s[i + 1..i + 3], 16).unwrap());
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).unwrap()
}

fn encoded(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn error(status: StatusCode, code: &str) -> Response {
    (status, format!("<Error><Code>{code}</Code></Error>")).into_response()
}

fn answer(store: &Shared, method: Method, uri: Uri, headers: HeaderMap, body: Bytes) -> Response {
    let header = |n: &str| headers.get(n).and_then(|v| v.to_str().ok()).unwrap_or("");
    // Signed with the key this stand-in knows, for its region.
    let auth = header("authorization");
    if !auth.starts_with("AWS4-HMAC-SHA256 Credential=test-id/")
        || !auth.contains("/test-region/s3/aws4_request")
        || header("x-amz-content-sha256").is_empty()
    {
        return error(StatusCode::FORBIDDEN, "AccessDenied");
    }
    let path = uri.path().strip_prefix("/desk-files/").unwrap_or("");
    let key = decoded(path);
    let mut s = store.lock().unwrap();
    s.seen.push((method.to_string(), key.clone()));
    let query: BTreeMap<String, String> = uri
        .query()
        .unwrap_or("")
        .split('&')
        .filter_map(|p| p.split_once('='))
        .map(|(n, v)| (decoded(n), decoded(v)))
        .collect();

    if method == Method::GET && query.get("list-type").map(String::as_str) == Some("2") {
        let prefix = query.get("prefix").cloned().unwrap_or_default();
        let max: usize = query
            .get("max-keys")
            .and_then(|m| m.parse().ok())
            .unwrap_or(1000);
        let skip: usize = query
            .get("continuation-token")
            .and_then(|t| t.parse().ok())
            .unwrap_or(0);
        // Every item, files and folders, in key order.
        let mut items: Vec<(String, bool)> = Vec::new();
        for k in s.objects.keys().filter(|k| k.starts_with(&prefix)) {
            let rest = &k[prefix.len()..];
            match rest.find('/') {
                Some(at) if query.contains_key("delimiter") => {
                    let folder = format!("{prefix}{}", &rest[..=at]);
                    if items.last().map(|(f, _)| f) != Some(&folder) {
                        items.push((folder, true));
                    }
                }
                _ => items.push((k.clone(), false)),
            }
        }
        let page: Vec<&(String, bool)> = items.iter().skip(skip).take(max).collect();
        let truncated = skip + page.len() < items.len();
        let mut xml = format!("<ListBucketResult><IsTruncated>{truncated}</IsTruncated>");
        for (k, folder) in &page {
            if *folder {
                xml += &format!(
                    "<CommonPrefixes><Prefix>{}</Prefix></CommonPrefixes>",
                    encoded(k)
                );
            } else {
                let size = s.objects[k].len();
                xml += &format!(
                    "<Contents><Key>{}</Key><LastModified>2026-12-18T10:00:00.000Z</LastModified><Size>{size}</Size></Contents>",
                    encoded(k)
                );
            }
        }
        if truncated {
            xml += &format!(
                "<NextContinuationToken>{}</NextContinuationToken>",
                skip + page.len()
            );
        }
        xml += "</ListBucketResult>";
        return xml.into_response();
    }
    match method {
        Method::HEAD => match s.objects.get(&key) {
            Some(v) => (
                [
                    ("content-length", v.len().to_string()),
                    ("last-modified", "Fri, 18 Dec 2026 10:00:00 GMT".to_string()),
                ],
                "",
            )
                .into_response(),
            None => StatusCode::NOT_FOUND.into_response(),
        },
        Method::GET => {
            let Some(v) = s.objects.get(&key) else {
                return error(StatusCode::NOT_FOUND, "NoSuchKey");
            };
            let end: usize = header("range")
                .strip_prefix("bytes=0-")
                .and_then(|e| e.parse().ok())
                .unwrap_or(usize::MAX);
            if v.is_empty() {
                return error(StatusCode::RANGE_NOT_SATISFIABLE, "InvalidRange");
            }
            let part = v[..v.len().min(end.saturating_add(1))].to_vec();
            (StatusCode::PARTIAL_CONTENT, part).into_response()
        }
        // As Cloudflare R2 does: every PUT states its length, an empty
        // one included.
        Method::PUT if header("content-length").is_empty() => {
            error(StatusCode::LENGTH_REQUIRED, "MissingContentLength")
        }
        Method::PUT => {
            let source = header("x-amz-copy-source");
            if !source.is_empty() {
                let from = decoded(source.strip_prefix("/desk-files/").unwrap_or(""));
                // As SeaweedFS does: an empty folder's own key is not copied.
                if from.ends_with('/') {
                    return error(StatusCode::NOT_FOUND, "NoSuchKey");
                }
                let Some(v) = s.objects.get(&from).cloned() else {
                    return error(StatusCode::NOT_FOUND, "NoSuchKey");
                };
                s.objects.insert(key, v);
                return "<CopyObjectResult></CopyObjectResult>".into_response();
            }
            if header("if-none-match") == "*" && s.objects.contains_key(&key) {
                return error(StatusCode::PRECONDITION_FAILED, "PreconditionFailed");
            }
            s.objects.insert(key, body.to_vec());
            StatusCode::OK.into_response()
        }
        Method::DELETE => {
            s.objects.remove(&key);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => error(StatusCode::BAD_REQUEST, "BadRequest"),
    }
}

/// Every key the place reached began with its prefix; the others were
/// left as they were.
fn kept_inside(store: &Shared) {
    let s = store.lock().unwrap();
    for (method, key) in &s.seen {
        assert!(key.is_empty() || key.starts_with(PREFIX), "{method} {key}");
    }
    assert_eq!(s.objects["other/secret.txt"], b"kept");
    assert_eq!(s.objects["team/files-old/x.txt"], b"kept");
}

const SEEDED: &[(&str, &str)] = &[
    ("team/files/logo.txt", "the logo"),
    ("team/files/drafts/", ""),
    ("team/files/empty.txt", ""),
    ("other/secret.txt", "kept"),
    // Shares the prefix's letters but not its folder.
    ("team/files-old/x.txt", "kept"),
];

#[tokio::test]
async fn a_bucket_is_read_and_listed() {
    let (endpoint, store) = stand_in(SEEDED).await;
    let b = bucket(&endpoint, "test-secret");

    let (bytes, more) = b.read(&rel("logo.txt"), 100).await.unwrap();
    assert_eq!((bytes.as_slice(), more), (&b"the logo"[..], false));
    let (bytes, more) = b.read(&rel("logo.txt"), 3).await.unwrap();
    assert_eq!((bytes.as_slice(), more), (&b"the"[..], true));
    assert_eq!(
        b.read(&rel("empty.txt"), 10).await.unwrap(),
        (vec![], false)
    );

    let (entries, more) = b.list(&Rel::root(), 10).await.unwrap();
    let names: Vec<String> = entries.iter().map(|e| e.path.to_string()).collect();
    assert_eq!(
        (names, more),
        (
            vec!["drafts".into(), "empty.txt".into(), "logo.txt".into()],
            false
        )
    );
    assert_eq!(entries[0].kind, Kind::Folder);
    assert_eq!(entries[2].size, Some(8));
    assert!(entries[2].modified.is_some());
    let (_, more) = b.list(&Rel::root(), 1).await.unwrap();
    assert!(more);
    // An empty folder lists as empty, not as missing.
    assert_eq!(b.list(&rel("drafts"), 10).await.unwrap(), (vec![], false));

    assert_eq!(
        b.read(&rel("missing.txt"), 10).await,
        Err(Error::NotFound("missing.txt".into()))
    );
    assert_eq!(
        b.list(&rel("missing"), 10).await,
        Err(Error::NotFound("missing".into()))
    );
    assert!(matches!(
        b.read(&rel("drafts"), 10).await,
        Err(Error::Refused(_))
    ));
    assert!(matches!(
        b.list(&rel("logo.txt"), 10).await,
        Err(Error::Refused(_))
    ));
    assert_eq!(b.info(&rel("drafts")).await.unwrap().kind, Kind::Folder);
    let logo = b.info(&rel("logo.txt")).await.unwrap();
    assert_eq!((logo.kind, logo.size), (Kind::File, Some(8)));
    kept_inside(&store);
}

#[tokio::test]
async fn files_are_made_replaced_and_moved() {
    let (endpoint, store) = stand_in(SEEDED).await;
    let b = bucket(&endpoint, "test-secret");

    b.write(&rel("drafts/post.md"), b"one", false)
        .await
        .unwrap();
    assert_eq!(
        b.write(&rel("drafts/post.md"), b"two", false).await,
        Err(Error::Exists("drafts/post.md".into()))
    );
    b.write(&rel("drafts/post.md"), b"two", true).await.unwrap();
    assert_eq!(
        store.lock().unwrap().objects["team/files/drafts/post.md"],
        b"two"
    );
    assert!(matches!(
        b.write(&rel("nowhere/post.md"), b"x", false).await,
        Err(Error::NotFound(_))
    ));
    assert!(matches!(
        b.write(&rel("drafts"), b"x", true).await,
        Err(Error::Refused(_))
    ));

    b.make_folder(&rel("archive/2026")).await.unwrap();
    assert!(matches!(
        b.make_folder(&rel("logo.txt/inner")).await,
        Err(Error::Refused(_))
    ));
    b.rename(&rel("drafts/post.md"), &rel("archive/2026/post.md"))
        .await
        .unwrap();
    assert_eq!(
        b.read(&rel("archive/2026/post.md"), 10).await.unwrap().0,
        b"two"
    );
    assert_eq!(
        b.read(&rel("drafts/post.md"), 10).await,
        Err(Error::NotFound("drafts/post.md".into()))
    );
    assert_eq!(
        b.rename(&rel("logo.txt"), &rel("archive")).await,
        Err(Error::Exists("archive".into()))
    );

    // A folder moves with everything in it.
    b.rename(&rel("archive"), &rel("drafts/old")).await.unwrap();
    assert_eq!(
        b.read(&rel("drafts/old/2026/post.md"), 10).await.unwrap().0,
        b"two"
    );
    assert_eq!(
        b.info(&rel("archive")).await,
        Err(Error::NotFound("archive".into()))
    );
    assert!(matches!(
        b.rename(&rel("drafts"), &rel("drafts/inner")).await,
        Err(Error::Refused(_))
    ));
    kept_inside(&store);
}

#[tokio::test]
async fn a_folder_of_a_bucket_is_removed_with_every_key_in_it() {
    let (endpoint, store) = stand_in(SEEDED).await;
    let b = bucket(&endpoint, "test-secret");
    // More keys than one page lists, and a neighbour sharing its letters.
    for n in 0..1100 {
        store
            .lock()
            .unwrap()
            .objects
            .insert(format!("team/files/drafts/{n}.md"), b"x".to_vec());
    }
    b.make_folder(&rel("drafts-kept")).await.unwrap();

    b.remove(&rel("drafts")).await.unwrap();
    assert_eq!(
        b.info(&rel("drafts")).await,
        Err(Error::NotFound("drafts".into()))
    );
    assert!(b.info(&rel("drafts-kept")).await.is_ok());
    b.remove(&rel("logo.txt")).await.unwrap();
    assert_eq!(
        b.remove(&rel("logo.txt")).await,
        Err(Error::NotFound("logo.txt".into()))
    );
    assert!(matches!(
        b.remove(&Rel::root()).await,
        Err(Error::Refused(_))
    ));
    kept_inside(&store);
}

#[tokio::test]
async fn the_tools_work_over_a_bucket() {
    let (endpoint, store) = stand_in(SEEDED).await;
    let b = bucket(&endpoint, "test-secret");
    let call = |name: &'static str, args: serde_json::Value, change: bool| {
        let b = &b;
        async move { agent_fs::tools::call(b, change, name, &args).await }
    };
    assert_eq!(
        call("read_file", json!({ "path": "logo.txt" }), false)
            .await
            .unwrap(),
        "the logo"
    );
    assert!(
        call(
            "create_file",
            json!({ "path": "drafts/a.md", "text": "x" }),
            false
        )
        .await
        .unwrap_err()
        .contains("may only be read")
    );
    call(
        "create_file",
        json!({ "path": "drafts/a.md", "text": "Ship on Thursday." }),
        true,
    )
    .await
    .unwrap();
    call(
        "edit_file",
        json!({ "path": "drafts/a.md", "find": "Thursday", "replace": "Friday" }),
        true,
    )
    .await
    .unwrap();
    assert_eq!(
        call("read_file", json!({ "path": "drafts/a.md" }), false)
            .await
            .unwrap(),
        "Ship on Friday."
    );
    let found = call("search", json!({ "path": "", "query": "Friday" }), false)
        .await
        .unwrap();
    assert!(found.contains("drafts/a.md"), "{found}");
    let tree = call(
        "list_folder",
        json!({ "path": "", "recursive": true }),
        false,
    )
    .await
    .unwrap();
    assert!(tree.contains("a.md"), "{tree}");
    kept_inside(&store);
}

#[tokio::test]
async fn a_wrong_key_or_address_reaches_nothing() {
    let (endpoint, _) = stand_in(SEEDED).await;
    let b = S3::new(Bucket {
        endpoint: endpoint.clone(),
        bucket: "desk-files".into(),
        prefix: "".into(),
        region: "test-region".into(),
        access_key_id: "someone-else".into(),
        secret_access_key: "x".into(),
    })
    .unwrap();
    assert!(matches!(
        b.read(&rel("team/files/logo.txt"), 10).await,
        Err(Error::Refused(_))
    ));

    let made = |endpoint: &str, bucket: &str, prefix: &str| {
        S3::new(Bucket {
            endpoint: endpoint.into(),
            bucket: bucket.into(),
            prefix: prefix.into(),
            region: "auto".into(),
            access_key_id: "id".into(),
            secret_access_key: "secret".into(),
        })
    };
    assert!(
        made("http://s3.example.com", "desk-files", "").is_err(),
        "plain http elsewhere"
    );
    assert!(
        made("https://s3.example.com/desk-files", "desk-files", "").is_err(),
        "a path"
    );
    assert!(
        made("https://s3.example.com", "Desk Files", "").is_err(),
        "not a bucket's name"
    );
    assert!(
        made("https://s3.example.com", "desk-files", "../up").is_err(),
        "a prefix outside"
    );
    assert!(made("https://s3.example.com", "desk-files", "team/files").is_ok());
    let debug = format!(
        "{:?}",
        made("https://s3.example.com", "desk-files", "").unwrap()
    );
    assert!(!debug.contains("secret"), "{debug}");
}

/// fella-fs serves a bucket named on its command line, with its key from
/// the environment.
#[tokio::test]
async fn fella_fs_serves_a_bucket() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let (endpoint, _) = stand_in(SEEDED).await;
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_fella-fs"))
        .arg("s3://desk-files/team/files")
        .env_clear()
        .env("AWS_ACCESS_KEY_ID", "test-id")
        .env("AWS_SECRET_ACCESS_KEY", "test-secret")
        .env("AWS_REGION", "test-region")
        .env("FELLA_FS_S3_ENDPOINT", &endpoint)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let ask = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                      "params": { "name": "read_file", "arguments": { "path": "logo.txt" } } });
    input
        .write_all(format!("{ask}\n").as_bytes())
        .await
        .unwrap();
    let line = lines.next_line().await.unwrap().unwrap();
    let answer: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(
        answer["result"]["content"][0]["text"], "the logo",
        "{answer}"
    );
    drop(input);
    child.wait().await.unwrap();
}
