//! Idempotency keys (RFC 0001, The API): a creating request may carry a
//! key of the client's choosing, and the same key sent again is answered
//! with the first answer instead of doing the work twice. A network retry
//! of "start a run" then starts one run.
//!
//! The key is recorded in the transaction that does the work, so the two
//! commit together or not at all. A second request with the key, arriving
//! while the first is still at work, waits on the key's row and then reads
//! the first answer. The same key with a different request is refused.
//!
//! Answers holding a secret shown once (a new key, an invite) are never
//! kept, so those requests take no idempotency key.

use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_postgres::Transaction;

use crate::Error;

/// An answer kept for a key: its HTTP status and body.
#[derive(Clone, Debug, PartialEq)]
pub struct Kept {
    pub status: u16,
    pub body: Value,
}

/// What a request is, for telling a retry from another request under the
/// same key.
pub fn fingerprint(method: &str, path: &str, body: &Value) -> Vec<u8> {
    let mut h = Sha256::new();
    h.update(method.as_bytes());
    h.update(b" ");
    h.update(path.as_bytes());
    h.update(b"\n");
    h.update(body.to_string().as_bytes());
    h.finalize().to_vec()
}

/// Checks a key before the work: the kept answer when this is a retry,
/// `None` when the work is to be done. Inside the caller's transaction.
pub async fn begin(
    tx: &Transaction<'_>,
    project_id: &str,
    key: &str,
    request: &[u8],
) -> Result<Option<Kept>, Error> {
    if key.is_empty() || key.len() > 255 {
        return Err(Error::Invalid(
            "an idempotency key is 1 to 255 characters".into(),
        ));
    }
    // Waits on a row another request is writing, until it commits or
    // rolls back.
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('idempotency:' || $1::text || ':' || $2::text))",
        &[&project_id, &key],
    )
    .await?;
    let row = tx
        .query_opt(
            "SELECT request_hash, status, response FROM agent_runtime.idempotency_keys
             WHERE project_id = $1::text::uuid AND key = $2",
            &[&project_id, &key],
        )
        .await?;
    match row {
        None => Ok(None),
        Some(r) => {
            let hash: Vec<u8> = r.get(0);
            if hash != request {
                return Err(Error::Invalid(
                    "this idempotency key was used for a different request".into(),
                ));
            }
            let status: i32 = r.get(1);
            Ok(Some(Kept {
                status: status as u16,
                body: r.get(2),
            }))
        }
    }
}

/// Keeps the answer for the key, in the transaction that did the work.
pub async fn finish(
    tx: &Transaction<'_>,
    project_id: &str,
    key: &str,
    request: &[u8],
    answer: &Kept,
) -> Result<(), Error> {
    tx.execute(
        "INSERT INTO agent_runtime.idempotency_keys (project_id, key, request_hash, status, response)
         VALUES ($1::text::uuid, $2, $3, $4, $5)",
        &[&project_id, &key, &request, &(answer.status as i32), &answer.body],
    )
    .await?;
    Ok(())
}
