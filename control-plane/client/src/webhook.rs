//! Checking a webhook tool call. `fella-server` signs each call it posts to
//! an application's tool with the project's webhook secret, in the header
//! `Fella-Signature: t=<unix seconds>,v1=<hex>`, where the hex is
//! HMAC-SHA256, keyed by the secret, of the seconds, a full stop and the
//! body. Check it before acting on the call: anyone can post to a URL.
//!
//! ```
//! use agentfellows_client::webhook;
//!
//! // What a handler is given: the header and the body's bytes, unparsed.
//! # let secret = "whs_test";
//! # let body = br#"{"tool":"posts.draft","arguments":{"text":"Hello"}}"#;
//! # let header = "t=1000,v1=00";
//! if !webhook::verify(secret, header, body, 1_000) {
//!     // Answer 401 and do nothing.
//! }
//! ```

use hmac::{Hmac, Mac};
use sha2::Sha256;

/// The header a webhook call's signature is in.
pub const SIGNATURE_HEADER: &str = "Fella-Signature";

/// How old a signed call may be, in seconds.
pub const TOLERANCE_SECONDS: i64 = 300;

/// HMAC over SHA-256, the signature's algorithm.
type HmacSha256 = Hmac<Sha256>;

/// Whether `header` is the secret's signature over `body`, made within
/// [`TOLERANCE_SECONDS`] of `now` (unix seconds). Pass the body exactly as
/// it arrived, before parsing it: the signature is over its bytes.
pub fn verify(secret: &str, header: &str, body: &[u8], now: i64) -> bool {
    let mut t = None;
    let mut v1 = None;
    for part in header.split(',') {
        match part.trim().split_once('=') {
            Some(("t", value)) => t = value.parse::<i64>().ok(),
            Some(("v1", value)) => v1 = unhex(value),
            _ => {}
        }
    }
    let (Some(t), Some(v1)) = (t, v1) else {
        return false;
    };
    if (now - t).abs() > TOLERANCE_SECONDS {
        return false;
    }
    let mut m = HmacSha256::new_from_slice(secret.as_bytes()).expect("HMAC takes any key");
    m.update(format!("{t}.").as_bytes());
    m.update(body);
    // `verify_slice` compares in constant time, so the answer's timing
    // tells nothing about the right signature.
    m.verify_slice(&v1).is_ok()
}

/// The same check as of the clock now.
pub fn verify_now(secret: &str, header: &str, body: &[u8]) -> bool {
    verify(secret, header, body, chrono::Utc::now().timestamp())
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
