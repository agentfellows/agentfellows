//! The console (RFC 0060): pages for the project's people, served at `/`
//! and every other path outside `/v1`. Its files are the repository's
//! `console/` folder, built into the program by `include_str!`, so the
//! server needs nothing beside it and each release's pages match its API.
//! The pages talk to the server only through `/v1`, as any client does.

use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};

/// One of the console's files: where it is served, what it is, and its
/// contents.
struct File {
    path: &'static str,
    kind: &'static str,
    body: &'static str,
}

/// `include_str!` reads a file at compile time, from a path relative to
/// this source file.
const FILES: &[File] = &[
    // agent-canvas's renderer, copied by scripts/vendor-agent-canvas.sh and
    // never edited here: it draws a run's canvases (RFC 0074).
    File {
        path: "/canvas/canvas.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/canvas.js"),
    },
    File {
        path: "/canvas/choice-context.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/choice-context.js"),
    },
    File {
        path: "/canvas/dom.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/dom.js"),
    },
    File {
        path: "/canvas/format.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/format.js"),
    },
    File {
        path: "/canvas/icons.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/icons.js"),
    },
    File {
        path: "/canvas/index.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/index.js"),
    },
    File {
        path: "/canvas/markdown.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/markdown.js"),
    },
    File {
        path: "/canvas/styles.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/styles.js"),
    },
    File {
        path: "/canvas/surface.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/surface.js"),
    },
    File {
        path: "/canvas/text.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/text.js"),
    },
    File {
        path: "/canvas/theme.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/theme.js"),
    },
    File {
        path: "/canvas/types.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/types.js"),
    },
    File {
        path: "/canvas/blocks/chart-data.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/chart-data.js"),
    },
    File {
        path: "/canvas/blocks/chart-svg.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/chart-svg.js"),
    },
    File {
        path: "/canvas/blocks/chart.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/chart.js"),
    },
    File {
        path: "/canvas/blocks/choice.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/choice.js"),
    },
    File {
        path: "/canvas/blocks/facts.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/facts.js"),
    },
    File {
        path: "/canvas/blocks/index.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/index.js"),
    },
    File {
        path: "/canvas/blocks/prose.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/prose.js"),
    },
    File {
        path: "/canvas/blocks/section.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/section.js"),
    },
    File {
        path: "/canvas/blocks/shared.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/shared.js"),
    },
    File {
        path: "/canvas/blocks/steps.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/steps.js"),
    },
    File {
        path: "/canvas/blocks/table.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/table.js"),
    },
    File {
        path: "/canvas/blocks/timeline.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvas/blocks/timeline.js"),
    },
    File {
        path: "/index.html",
        kind: "text/html; charset=utf-8",
        body: include_str!("../../../console/index.html"),
    },
    File {
        path: "/style.css",
        kind: "text/css; charset=utf-8",
        body: include_str!("../../../console/style.css"),
    },
    File {
        path: "/app.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/app.js"),
    },
    File {
        path: "/api.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/api.js"),
    },
    File {
        path: "/agent-settings.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/agent-settings.js"),
    },
    File {
        path: "/pages.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/pages.js"),
    },
    File {
        path: "/escalations.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/escalations.js"),
    },
    File {
        path: "/events-out.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/events-out.js"),
    },
    File {
        path: "/health.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/health.js"),
    },
    File {
        path: "/models.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/models.js"),
    },
    File {
        path: "/scheduled.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/scheduled.js"),
    },
    File {
        path: "/notifications.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/notifications.js"),
    },
    File {
        path: "/sign-in.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/sign-in.js"),
    },
    File {
        path: "/keys.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/keys.js"),
    },
    File {
        path: "/halt.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/halt.js"),
    },
    File {
        path: "/dom.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/dom.js"),
    },
    File {
        path: "/logos.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/logos.js"),
    },
    File {
        path: "/canvases.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/canvases.js"),
    },
    File {
        path: "/runs.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/runs.js"),
    },
    File {
        path: "/commands.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/commands.js"),
    },
    File {
        path: "/questions.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/questions.js"),
    },
    File {
        path: "/approvals.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/approvals.js"),
    },
    File {
        path: "/agents.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/agents.js"),
    },
    File {
        path: "/audit.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/audit.js"),
    },
    File {
        path: "/getting-started.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/getting-started.js"),
    },
    File {
        path: "/insights.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/insights.js"),
    },
    File {
        path: "/people.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/people.js"),
    },
    File {
        path: "/passkeys.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/passkeys.js"),
    },
    File {
        path: "/connections.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/connections.js"),
    },
    File {
        path: "/services.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/services.js"),
    },
    File {
        path: "/markdown.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/markdown.js"),
    },
    File {
        path: "/memory.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/memory.js"),
    },
    File {
        path: "/files.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/files.js"),
    },
    File {
        path: "/budgets.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/budgets.js"),
    },
    File {
        path: "/tools.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/tools.js"),
    },
    File {
        path: "/skills.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/skills.js"),
    },
    File {
        path: "/skill-edit.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/skill-edit.js"),
    },
    File {
        path: "/plugins.js",
        kind: "text/javascript; charset=utf-8",
        body: include_str!("../../../console/plugins.js"),
    },
    File {
        path: "/logo.svg",
        kind: "image/svg+xml",
        body: include_str!("../../../console/logo.svg"),
    },
    File {
        path: "/mark.svg",
        kind: "image/svg+xml",
        body: include_str!("../../../console/mark.svg"),
    },
];

/// What a page may load: its own files and `/v1`, nothing from another
/// origin, no inline script, and never inside another site's frame.
pub const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
     img-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; \
     frame-ancestors 'none'";

/// The answer to a `GET` of `path` outside `/v1`: the file at that path,
/// or the console's page, which its script draws from the address. Every
/// file sits at the root, so a root path with a dot, such as `/nothing.js`,
/// is a file that is not found; a deeper one, such as
/// `/tools/tickets.refund`, is a page, as tool names hold dots.
pub fn answer(path: &str) -> Response {
    let file = FILES.iter().find(|f| f.path == path).or_else(|| {
        let at_root = path.matches('/').count() == 1;
        if at_root && path.contains('.') {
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
    fn a_page_without_a_file_is_the_console() {
        for path in ["/", "/runs", "/join", "/runs/abc", "/tools/tickets.refund"] {
            let resp = answer(path);
            assert_eq!(resp.status(), StatusCode::OK, "{path}");
            assert_eq!(
                resp.headers()[header::CONTENT_TYPE],
                "text/html; charset=utf-8"
            );
        }
    }

    #[test]
    fn the_canvas_renderer_is_served_whole() {
        // Each module imports its neighbours by relative path, so one left
        // out would break the page that loads the first.
        let on_disk = std::fs::read_dir(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../console/canvas/blocks"
        ))
        .unwrap()
        .count();
        let served = FILES
            .iter()
            .filter(|f| f.path.starts_with("/canvas/blocks/"))
            .count();
        assert_eq!(served, on_disk);
        let resp = answer("/canvas/canvas.js");
        assert_eq!(
            resp.headers()[header::CONTENT_TYPE],
            "text/javascript; charset=utf-8"
        );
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
