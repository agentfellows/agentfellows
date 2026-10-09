//! A namespace's hook and wake URLs, its signing secret, and the queue of
//! wakes to post to the application (RFC 0004).

use rusqlite::{Connection, OptionalExtension, params};

use super::{Store, hex};
use crate::Error;
use crate::model::{HookSettings, HookUpdate, Wake};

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
        self.with(move |c| load(c, &ns)).await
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
        self.with(move |c| {
            let current = load(c, &ns)?;
            let hook_url = update.hook_url.unwrap_or(current.hook_url);
            let wake_url = update.wake_url.unwrap_or(current.wake_url);
            c.execute(
                "INSERT INTO hooks (namespace, hook_url, wake_url, signing_secret) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT (namespace) DO UPDATE SET hook_url = excluded.hook_url, wake_url = excluded.wake_url",
                params![ns, hook_url, wake_url, secret],
            )?;
            load(c, &ns)
        })
        .await
    }

    /// Replaces the signing secret.
    pub async fn rotate_secret(&self, ns: &str) -> Result<HookSettings, Error> {
        let secret = new_secret()?;
        let ns = ns.to_string();
        self.with(move |c| {
            c.execute(
                "INSERT INTO hooks (namespace, signing_secret) VALUES (?1, ?2)
                 ON CONFLICT (namespace) DO UPDATE SET signing_secret = excluded.signing_secret",
                params![ns, secret],
            )?;
            load(c, &ns)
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
    /// first.
    pub async fn wakes_to_send(&self, now: &str, limit: i64) -> Result<Vec<Outgoing>, Error> {
        let now = now.to_string();
        self.with(move |c| {
            let mut stmt = c.prepare(
                "SELECT w.namespace, h.wake_url, h.signing_secret, w.id, w.address, w.deliveries,
                     w.opened_at, w.emitted_at, w.attempts
                 FROM wakes w JOIN hooks h ON h.namespace = w.namespace
                 WHERE w.sent_at IS NULL AND w.given_up_at IS NULL AND w.next_attempt_at <= ?1
                   AND h.wake_url IS NOT NULL
                 ORDER BY w.next_attempt_at LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![now, limit], |r| {
                Ok(Outgoing {
                    namespace: r.get(0)?,
                    url: r.get(1)?,
                    secret: r.get(2)?,
                    wake: Wake {
                        id: r.get(3)?,
                        address: r.get(4)?,
                        deliveries: r.get(5)?,
                        opened_at: r.get(6)?,
                        emitted_at: r.get(7)?,
                    },
                    attempts: r.get(8)?,
                })
            })?;
            Ok(rows.collect::<Result<Vec<_>, _>>()?)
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
        self.with(move |c| {
            let at = crate::model::now();
            if sent {
                c.execute(
                    "UPDATE wakes SET sent_at = ?2, attempts = attempts + 1 WHERE id = ?1",
                    params![id, at],
                )?;
            } else if let Some(retry_at) = retry_at {
                c.execute(
                    "UPDATE wakes SET next_attempt_at = ?2, attempts = attempts + 1 WHERE id = ?1",
                    params![id, retry_at],
                )?;
            } else {
                c.execute(
                    "UPDATE wakes SET given_up_at = ?2, attempts = attempts + 1 WHERE id = ?1",
                    params![id, at],
                )?;
            }
            Ok(())
        })
        .await
    }
}

fn load(c: &Connection, ns: &str) -> Result<HookSettings, Error> {
    let row = c
        .query_row(
            "SELECT hook_url, wake_url, signing_secret FROM hooks WHERE namespace = ?1",
            params![ns],
            |r| {
                Ok(HookSettings {
                    hook_url: r.get(0)?,
                    wake_url: r.get(1)?,
                    signing_secret: r.get(2)?,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or(HookSettings {
        hook_url: None,
        wake_url: None,
        signing_secret: None,
    }))
}

/// A new signing secret: `whsec_` and 32 random bytes in hex.
fn new_secret() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Store(format!("random: {e}")))?;
    Ok(format!("whsec_{}", hex(&bytes)))
}
