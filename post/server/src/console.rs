//! The console, served from the binary (RFC 0007). Paths under `/v1` are the
//! API; every other path is the console's: a file of its build, or its page,
//! whose router takes the path from there.

use axum::http::{HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};

// The list `build.rs` wrote: every file of console/dist, in the binary.
include!(concat!(env!("OUT_DIR"), "/console_assets.rs"));

/// Scripts and styles from the console itself only. Inline style
/// attributes are allowed, since the console sets a few, and `data:` fonts,
/// since the build inlines the smallest font files.
const POLICY: &str = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; font-src 'self' data:";

const NOT_BUILT: &str = "<!doctype html><meta charset=utf-8><title>agent-post</title>
<body style=\"font-family: ui-monospace, monospace; max-width: 40em; margin: 4em auto; line-height: 1.5\">
<h1>agent-post</h1>
<p>The API is at <code>/v1</code>. The console is not built into this binary.</p>
<p>Build it with <code>pnpm --dir console install</code> and <code>pnpm --dir console build</code>,
then build agent-post again.</p>";

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if let Some((_, bytes)) = ASSETS.iter().find(|(p, _)| *p == path && !path.is_empty()) {
        let mut response = (
            StatusCode::OK,
            [(header::CONTENT_TYPE, content_type(path))],
            *bytes,
        )
            .into_response();
        // Built files have content hashes in their names, so they never change.
        if path.starts_with("assets/") {
            response.headers_mut().insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            );
        }
        return secured(response);
    }
    let page = ASSETS
        .iter()
        .find(|(p, _)| *p == "index.html")
        .map(|(_, b)| *b);
    let response = match page {
        Some(index) => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            index,
        )
            .into_response(),
        None => (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
            NOT_BUILT,
        )
            .into_response(),
    };
    secured(response)
}

fn secured(mut response: Response) -> Response {
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(POLICY),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    response
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit_once('.').map(|(_, ext)| ext) {
        Some("html") => "text/html; charset=utf-8",
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}
