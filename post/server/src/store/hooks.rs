//! A namespace's hook and wake URLs, its signing secret, and the queue of
//! wakes to post to the application (RFC 0004).

use super::db::{Db, params};
use super::wakes::wake;
use super::{Store, hex};
use crate::Error;
use crate::model::{HookSettings, HookUpdate, Wake, time_from_now};

/// How long a process holds a wake it is posting before another may try.
const POST_LEASE_MS: i64 = 30_000;

/// A wake to post to a namespace's wake URL.
#[derive(Clone, Debug)]
pub struct Outgoing {
    pub namespace: String,
    pub url: String,
    pub secret: String,
    pub wake: Wake,
    /// Tries so far, before this one.
    pub attempts: i64,
}

impl Store {
    pub async fn hooks(&self, ns: &str) -> Result<HookSettings, Error> {
        let ns = ns.to_string();
        self.with(move |db| load(db, &ns)).await
    }

    /// Changes the hook and wake URLs. A namespace gets its signing secret
    /// the first time it sets either.
    pub async fn set_hooks(&self, ns: &str, update: HookUpdate) -> Result<HookSettings, Error> {
        for url in [&update.hook_url, &update.wake_url]
            .into_iter()
            .flatten()
            .flatten()
        {
            if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() > 2000 {
                return Err(Error::Invalid(format!(
                    "{url:?}: use an http:// or https:// URL"
                )));
            }
        }
        let secret = new_secret()?;
        let ns = ns.to_string();
        self.with(move |db| {
            let current = load(db, &ns)?;
            let hook_url = update.hook_url.unwrap_or(current.hook_url);
            let wake_url = update.wake_url.unwrap_or(current.wake_url);
            db.execute(
                "INSERT INTO hooks (namespace, hook_url, wake_url, signing_secret) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (namespace) DO UPDATE SET hook_url = excluded.hook_url, wake_url = excluded.wake_url",
                params![ns, hook_url, wake_url, secret],
            )?;
            load(db, &ns)
        })
        .await
    }

    /// Replaces the signing secret.
    pub async fn rotate_secret(&self, ns: &str) -> Result<HookSettings, Error> {
        let secret = new_secret()?;
        let ns = ns.to_string();
        self.with(move |db| {
            db.execute(
                "INSERT INTO hooks (namespace, signing_secret) VALUES (?1, ?2)
                 ON CONFLICT (namespace) DO UPDATE SET signing_secret = excluded.signing_secret",
                params![ns, secret],
            )?;
            load(db, &ns)
        })
        .await
    }

    /// The hook to ask before a delivery, with the secret to sign by, if the
    /// namespace has one.
    pub async fn hook_target(&self, ns: &str) -> Result<Option<(String, String)>, Error> {
        let settings = self.hooks(ns).await?;
        Ok(settings.hook_url.zip(settings.signing_secret))
    }

    /// Emitted wakes due to be posted to their namespace's wake URL, oldest
    /// first, each claimed for 30 seconds: a compare-and-set on its next
    /// attempt, so with several processes only one posts it at a time.
    pub async fn wakes_to_send(&self, now: &str, limit: i64) -> Result<Vec<Outgoing>, Error> {
        let now = now.to_string();
        self.with(move |db| {
            let due = db.query(
                "SELECT w.id, w.address, w.deliveries, w.opened_at, w.emitted_at,
                     w.namespace, h.wake_url, h.signing_secret, w.attempts, w.next_attempt_at
                 FROM wakes w JOIN hooks h ON h.namespace = w.namespace
                 WHERE w.sent_at IS NULL AND w.given_up_at IS NULL AND w.next_attempt_at <= ?1
                   AND h.wake_url IS NOT NULL
                 ORDER BY w.next_attempt_at LIMIT ?2",
                params![now, limit],
            )?;
            let lease = time_from_now(POST_LEASE_MS);
            let mut claimed = Vec::new();
            for r in &due {
                let won = db.execute(
                    "UPDATE wakes SET next_attempt_at = ?3
                     WHERE id = ?1 AND next_attempt_at = ?2 AND sent_at IS NULL",
                    params![r.int(0)?, r.text(9)?, lease.as_str()],
                )?;
                if won == 1 {
                    claimed.push(Outgoing {
                        wake: wake(r)?,
                        namespace: r.text(5)?,
                        url: r.text(6)?,
                        secret: r.text(7)?,
                        attempts: r.int(8)?,
                    });
                }
            }
            Ok(claimed)
        })
        .await
    }

    /// Records the outcome of posting a wake: sent, or tried again at
    /// `retry_at`, or given up when that is `None`.
    pub async fn wake_posted(
        &self,
        id: i64,
        sent: bool,
        retry_at: Option<String>,
    ) -> Result<(), Error> {
        self.with(move |db| {
            let at = crate::model::now();
            if sent {
                db.execute(
                    "UPDATE wakes SET sent_at = ?2, attempts = attempts + 1 WHERE id = ?1",
                    params![id, at],
                )?;
            } else if let Some(retry_at) = retry_at {
                db.execute(
                    "UPDATE wakes SET next_attempt_at = ?2, attempts = attempts + 1 WHERE id = ?1",
                    params![id, retry_at],
                )?;
            } else {
                db.execute(
                    "UPDATE wakes SET given_up_at = ?2, attempts = attempts + 1 WHERE id = ?1",
                    params![id, at],
                )?;
            }
            Ok(())
        })
        .await
    }
}

fn load(db: &mut Db, ns: &str) -> Result<HookSettings, Error> {
    let row = db.query_opt(
        "SELECT hook_url, wake_url, signing_secret FROM hooks WHERE namespace = ?1",
        params![ns],
    )?;
    Ok(match row {
        Some(r) => HookSettings {
            hook_url: r.opt_text(0)?,
            wake_url: r.opt_text(1)?,
            signing_secret: r.opt_text(2)?,
        },
        None => HookSettings {
            hook_url: None,
            wake_url: None,
            signing_secret: None,
        },
    })
}

/// A new signing secret: `whsec_` and 32 random bytes in hex.
fn new_secret() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Store(format!("random: {e}")))?;
    Ok(format!("whsec_{}", hex(&bytes)))
}
