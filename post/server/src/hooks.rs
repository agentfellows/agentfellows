//! Calls to the application (RFC 0004): the pre-delivery hook and posting
//! wakes, each signed with the namespace's secret so the application can
//! tell they came from agent-post.

use std::time::Duration;

use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;

use crate::Error;
use crate::store::{Outgoing, hex};

/// How long the application has to answer a hook or a wake.
pub const TIMEOUT: Duration = Duration::from_secs(5);

/// The header every call carries.
pub const SIGNATURE_HEADER: &str = "x-agent-post-signature";

/// `t=<unix seconds>,v1=<hex HMAC-SHA256 of "t.body">`, keyed by `secret`.
pub fn sign(secret: &str, timestamp: i64, body: &str) -> String {
    format!("t={timestamp},v1={}", hex(&mac(secret, timestamp, body)))
}

/// Checks a signature header against a body, as an application would: the
/// HMAC must match, compared in constant time, and the time be within
/// `tolerance` seconds of `now`.
pub fn verify(secret: &str, header: &str, body: &str, now: i64, tolerance: i64) -> bool {
    let mut timestamp = None;
    let mut given = None;
    for part in header.split(',') {
        match part.split_once('=') {
            Some(("t", t)) => timestamp = t.parse::<i64>().ok(),
            Some(("v1", v)) => given = Some(v.to_string()),
            _ => {}
        }
    }
    let (Some(t), Some(given)) = (timestamp, given) else {
        return false;
    };
    if (now - t).abs() > tolerance {
        return false;
    }
    let Some(given) = unhex(&given) else {
        return false;
    };
    // `verify_slice` compares in constant time, so the time taken does not
    // reveal how much of a forged signature was right.
    let mut m =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes a key of any length");
    m.update(format!("{t}.{body}").as_bytes());
    m.verify_slice(&given).is_ok()
}

fn mac(secret: &str, timestamp: i64, body: &str) -> Vec<u8> {
    let mut m =
        Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("HMAC takes a key of any length");
    m.update(format!("{timestamp}.{body}").as_bytes());
    m.finalize().into_bytes().to_vec()
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

fn unix_now() -> i64 {
    jiff::Timestamp::now().as_second()
}

/// Posts a signed JSON body. Returns the status and the answer's text.
async fn post(
    http: &reqwest::Client,
    url: &str,
    secret: &str,
    body: &Value,
) -> Result<(u16, String), String> {
    let text = body.to_string();
    let response = http
        .post(url)
        .timeout(TIMEOUT)
        .header("content-type", "application/json")
        .header(SIGNATURE_HEADER, sign(secret, unix_now(), &text))
        .body(text)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status = response.status().as_u16();
    Ok((status, response.text().await.unwrap_or_default()))
}

/// Asks the hook whether a message may be delivered. `Ok` means allowed;
/// otherwise `refused_by_hook` with the application's reason, or
/// `hook_unavailable` for any answer that is not a clear yes or no.
pub async fn check(
    http: &reqwest::Client,
    url: &str,
    secret: &str,
    message: &Value,
    recipients: &[String],
) -> Result<(), Error> {
    let body = json!({ "type": "delivery.check", "message": message, "recipients": recipients });
    ask(http, url, secret, body).await
}

/// Asks the hook about a room post (RFC 0008): the same answers as for a
/// delivery, with `"type": "room.post"` and the tagged members as recipients.
pub async fn check_post(
    http: &reqwest::Client,
    url: &str,
    secret: &str,
    post: &Value,
    recipients: &[String],
) -> Result<(), Error> {
    let body = json!({ "type": "room.post", "message": post, "recipients": recipients });
    ask(http, url, secret, body).await
}

/// Puts a question to the hook: `Ok` for a clear yes, `refused_by_hook`
/// with the application's reason for a clear no, `hook_unavailable` for
/// anything else.
async fn ask(http: &reqwest::Client, url: &str, secret: &str, body: Value) -> Result<(), Error> {
    let unavailable = |why: String| {
        Error::HookUnavailable(format!(
            "the application's hook did not answer properly: {why}"
        ))
    };
    let (status, text) = post(http, url, secret, &body).await.map_err(unavailable)?;
    if status != 200 {
        return Err(unavailable(format!("status {status}")));
    }
    let answer: Value = serde_json::from_str(&text).map_err(|_| unavailable("not JSON".into()))?;
    match answer["allow"].as_bool() {
        Some(true) => Ok(()),
        Some(false) => Err(Error::RefusedByHook(
            answer["reason"]
                .as_str()
                .unwrap_or("refused by the application")
                .to_string(),
        )),
        None => Err(unavailable("no \"allow\" in the answer".into())),
    }
}

/// Posts a wake to its namespace's wake URL. Returns whether it was taken
/// (any 2xx answer).
pub async fn post_wake(http: &reqwest::Client, out: &Outgoing) -> bool {
    let body = json!({ "type": "wake", "wake": out.wake });
    matches!(
        post(http, &out.url, &out.secret, &body).await,
        Ok((200..=299, _))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_signature_verifies_and_a_changed_one_does_not() {
        let header = sign("whsec_x", 1_791_540_000, "{\"a\":1}");
        assert!(header.starts_with("t=1791540000,v1="));
        assert!(verify("whsec_x", &header, "{\"a\":1}", 1_791_540_100, 300));
        assert!(
            !verify("whsec_x", &header, "{\"a\":2}", 1_791_540_100, 300),
            "another body"
        );
        assert!(
            !verify("whsec_y", &header, "{\"a\":1}", 1_791_540_100, 300),
            "another secret"
        );
        assert!(
            !verify("whsec_x", &header, "{\"a\":1}", 1_791_541_000, 300),
            "too old"
        );
        assert!(!verify("whsec_x", "t=1,v1=zz", "{}", 1, 300), "not hex");
    }
}
