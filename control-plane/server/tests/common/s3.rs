//! A stand-in S3 on this machine for a bucket as a project's files place
//! (RFC 0072): one bucket, `desk-files`, that answers only requests signed
//! with the key id `test-id` for the region `test-region`, as agent-fs's
//! own tests' stand-in does.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::body::Bytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};

/// The bucket's keys and what each holds.
pub type Objects = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

/// Starts the stand-in: its address and its keys.
pub async fn start() -> (String, Objects) {
    let store: Objects = Arc::default();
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

type Shared = Objects;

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
    let mut objects = store.lock().unwrap();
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
        for k in objects.keys().filter(|k| k.starts_with(&prefix)) {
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
                let size = objects[k].len();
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
        Method::HEAD => match objects.get(&key) {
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
            let Some(v) = objects.get(&key) else {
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
                let Some(v) = objects.get(&from).cloned() else {
                    return error(StatusCode::NOT_FOUND, "NoSuchKey");
                };
                objects.insert(key, v);
                return "<CopyObjectResult></CopyObjectResult>".into_response();
            }
            if header("if-none-match") == "*" && objects.contains_key(&key) {
                return error(StatusCode::PRECONDITION_FAILED, "PreconditionFailed");
            }
            objects.insert(key, body.to_vec());
            StatusCode::OK.into_response()
        }
        Method::DELETE => {
            objects.remove(&key);
            StatusCode::NO_CONTENT.into_response()
        }
        _ => error(StatusCode::BAD_REQUEST, "BadRequest"),
    }
}
