//! The dashboard (RFC 0060): pages for the project's people, served at `/`
//! and every other path outside `/v1`. Its files are the repository's
//! `dashboard/` folder, built into the program by `include_str!`, so the
//! server needs nothing beside it and each release's pages match its API.
//! The pages talk to the server only through `/v1`, as any client does.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

/// One of the dashboard's files: where it is served, what it is, and its
/// contents.
struct File {
    path: &'static str,
    kind: &'static str,
    body: &'static str,
}

/// `include_str!` reads a file at compile time, from a path relative to
/// this source file.
const FILES: &[File] = &[
    File {
        path: "/index.html",
        kind: "text/html; charset=utf-8",
        body: include_str!("../../../dashboard/index.html"),
    },
    File {
        path: "/style.css",
        kind: "text/css; charset=utf-8",
        body: include_str!("../../../dashboard/style.css"),
    },
    File {
        path: "/app.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../dashboard/app.js"),
    },
    File {
        path: "/api.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../dashboard/api.js"),
    },
    File {
        path: "/pages.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../dashboard/pages.js"),
    },
    File {
        path: "/dom.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../dashboard/dom.js"),
    },
    File {
        path: "/runs.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../dashboard/runs.js"),
    },
    File {
        path: "/approvals.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../dashboard/approvals.js"),
    },
    File {
        path: "/agents.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../dashboard/agents.js"),
    },
    File {
        path: "/audit.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../dashboard/audit.js"),
    },
    File {
        path: "/people.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../dashboard/people.js"),
    },
    File {
        path: "/passkeys.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../dashboard/passkeys.js"),
    },
    File {
        path: "/mark.svg",
        kind: "image/svg+xml",
        body: include_str!("../../../dashboard/mark.svg"),
    },
];

/// What a page may load: its own files and `/v1`, nothing from another
/// origin, no inline script, and never inside another site's frame.
pub const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; \
     frame-ancestors 'none'";

/// The answer to a `GET` of `path` outside `/v1`: the file at that path,
/// or the dashboard's page for any path with no file extension, which its
/// script draws from the address. Anything else is not found.
pub fn answer(path: &str) -> Response {
    let file = FILES.iter().find(|f| f.path == path).or_else(|| {
        let last = path.rsplit('/').next().unwrap_or("");
        if last.contains('.') {
            None
        } else {
            FILES.iter().find(|f| f.path == "/index.html")
        }
    });
    let Some(file) = file else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let mut resp = file.body.into_response();
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(file.kind));
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(POLICY),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    // The files change with the program: asked again each time, they are
    // never a release behind.
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_without_a_file_is_the_dashboard() {
        for path in ["/", "/runs", "/join", "/runs/abc"] {
            let resp = answer(path);
            assert_eq!(resp.status(), StatusCode::OK, "{path}");
            assert_eq!(
                resp.headers()[header::CONTENT_TYPE],
                "text/html; charset=utf-8"
            );
        }
    }

    #[test]
    fn a_missing_file_is_not_found() {
        assert_eq!(answer("/nothing.js").status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn every_answer_carries_the_policy() {
        let resp = answer("/app.js");
        assert_eq!(resp.headers()[header::CONTENT_SECURITY_POLICY], POLICY);
        assert_eq!(resp.headers()[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
    }
}
