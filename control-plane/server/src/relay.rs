//! The model relay (RFC 0062, section 4b): a sandbox host the server
//! started holds no model key. Its agent-workspace sends each model call
//! to the server, with a key of the host's own; the server checks that key
//! against the pool's hosts and hands the call to the broker, the one
//! program that reads keys, which adds the model provider's key and sends
//! it on. The reply streams back the same way.
//!
//! Both halves are here: the server's door, [`messages`] and
//! [`count_tokens`], and the broker's [`Relay`]. They speak Anthropic's
//! Messages API, as agent-workspace does, and refuse in its form, so the
//! harness in the sandbox reads why.

use std::time::Duration;

use agent_coffer::Secret;
use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use runtime::broker::{RELAY_HEADERS, RELAY_PATHS};
use serde_json::json;

use crate::Api;

/// The model provider the broker sends relayed calls to, and its key.
pub struct Relay {
    url: String,
    key: Secret,
    http: reqwest::Client,
}

impl Relay {
    /// Sends calls to the provider at `url`, such as
    /// `https://api.anthropic.com`, with `key`.
    pub fn new(url: &str, key: Secret) -> Relay {
        Relay {
            url: url.trim_end_matches('/').to_string(),
            key,
            // A reply may stream for many minutes: no limit on the whole
            // request, only on a silence.
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .read_timeout(Duration::from_secs(300))
                .build()
                .expect("an HTTP client"),
        }
    }

    /// One call: `path` must be one of [`RELAY_PATHS`]. Only the headers of
    /// [`RELAY_HEADERS`] go on, with the key added here.
    pub async fn call(&self, path: &str, headers: &HeaderMap, body: Bytes) -> Response {
        if !RELAY_PATHS.contains(&path) {
            return refused(
                StatusCode::NOT_FOUND,
                "not_found_error",
                "the relay passes on model calls alone",
            );
        }
        let mut req = self.http.post(format!("{}/{path}", self.url));
        for (name, value) in passed_on(headers) {
            req = req.header(name, value);
        }
        let sent = req
            .header("x-api-key", self.key.expose())
            .body(body)
            .send()
            .await;
        match sent {
            Ok(reply) => streamed(reply),
            // `without_url` keeps the provider's address out of the answer.
            Err(e) => refused(
                StatusCode::BAD_GATEWAY,
                "api_error",
                &format!("the model provider: {}", e.without_url()),
            ),
        }
    }
}

/// The headers of [`RELAY_HEADERS`] that `headers` has, to pass on.
fn passed_on(headers: &HeaderMap) -> Vec<(String, String)> {
    RELAY_HEADERS
        .iter()
        .filter_map(|name| {
            let value = headers.get(*name)?.to_str().ok()?;
            Some((name.to_string(), value.to_string()))
        })
        .collect()
}

/// A reply passed on as it arrives, with its status and type, so a
/// streamed answer reaches the harness piece by piece.
pub fn streamed(reply: reqwest::Response) -> Response {
    let status = StatusCode::from_u16(reply.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let kind = reply.headers().get(reqwest::header::CONTENT_TYPE).cloned();
    // `unfold` turns a state and a step into a stream: each step reads the
    // next piece. The state is none once the reply has failed, so a broken
    // reply ends the stream after its error.
    let pieces = futures_util::stream::unfold(Some(reply), |reply| async move {
        let mut reply = reply?;
        match reply.chunk().await {
            Ok(Some(piece)) => Some((Ok(piece), Some(reply))),
            Ok(None) => None,
            Err(e) => Some((Err(std::io::Error::other(e.without_url())), None)),
        }
    });
    let mut resp = Response::new(Body::from_stream(pieces));
    *resp.status_mut() = status;
    if let Some(kind) = kind
        && let Ok(kind) = header::HeaderValue::from_bytes(kind.as_bytes())
    {
        resp.headers_mut().insert(header::CONTENT_TYPE, kind);
    }
    resp
}

/// A refusal in Anthropic's form, which the harness reads.
pub fn refused(status: StatusCode, kind: &str, message: &str) -> Response {
    let body = json!({ "type": "error", "error": { "type": kind, "message": message } });
    (status, axum::Json(body)).into_response()
}

/// `POST /v1/model/v1/messages`: a reply, from a pool host.
pub async fn messages(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Response {
    relay(&api, "v1/messages", &headers, body).await
}

/// `POST /v1/model/v1/messages/count_tokens`: a request's tokens counted,
/// from a pool host.
pub async fn count_tokens(State(api): State<Api>, headers: HeaderMap, body: Bytes) -> Response {
    relay(&api, "v1/messages/count_tokens", &headers, body).await
}

/// Takes a call only with the key of a pool host that is starting or
/// ready, then hands it to the broker.
async fn relay(api: &Api, path: &str, headers: &HeaderMap, body: Bytes) -> Response {
    let key = headers
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    // A server with no pool has no hosts, so no key is one of theirs.
    let host = match runtime::host_pool::get() {
        Some(host_pool) => host_pool.host_of_relay_key(&api.pool, key).await,
        None => Ok(None),
    };
    match host {
        Ok(Some(_host)) => {}
        Ok(None) => {
            return refused(
                StatusCode::UNAUTHORIZED,
                "authentication_error",
                "not the key of a sandbox host this server started",
            );
        }
        Err(e) => {
            eprintln!("fella-server: the model relay: {e}");
            return refused(
                StatusCode::INTERNAL_SERVER_ERROR,
                "api_error",
                "the server could not check the host's key",
            );
        }
    }
    match api
        .broker
        .relay(path, &passed_on(headers), body.to_vec())
        .await
    {
        Ok(reply) => streamed(reply),
        Err(why) => {
            eprintln!("fella-server: the model relay: {why}");
            refused(
                StatusCode::BAD_GATEWAY,
                "api_error",
                "the server's broker could not be reached",
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_model_calls_headers_go_on() {
        let mut h = HeaderMap::new();
        h.insert("content-type", "application/json".parse().unwrap());
        h.insert("anthropic-version", "2023-06-01".parse().unwrap());
        h.insert("x-api-key", "the-hosts-own".parse().unwrap());
        h.insert("authorization", "Bearer x".parse().unwrap());
        h.insert("cookie", "a=b".parse().unwrap());
        let mut got = passed_on(&h);
        got.sort();
        assert_eq!(
            got,
            [
                ("anthropic-version".to_string(), "2023-06-01".to_string()),
                ("content-type".to_string(), "application/json".to_string()),
            ]
        );
    }
}
