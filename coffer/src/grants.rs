//! Grants: who may use which secret, through which tool, for how long.

use std::time::{Duration, SystemTime};

use deadpool_postgres::Pool;
use tokio_postgres::Row;

use crate::{Error, Secret, Store, valid_name};

/// The longest a grant may last. A grant covers one run of an agent, and a
/// grant that outlives its run is a key left in the door.
pub const MAX_TTL: Duration = Duration::from_secs(60 * 60);

/// What [`Coffer::grant`] is asked for.
#[derive(Debug, Clone)]
pub struct GrantRequest<'a> {
    /// The secret's name in the store.
    pub secret: &'a str,
    /// Who may use it, an identifier the application chooses: a run of an
    /// agent, so that ending the run can revoke everything it held.
    pub holder: &'a str,
    /// The one tool that may use the secret for the holder.
    pub tool: &'a str,
    /// Why, in plain words, for the record.
    pub purpose: &'a str,
    /// How long the grant lasts, at most [`MAX_TTL`].
    pub ttl: Duration,
}

/// A grant, as recorded. It never holds the secret's value.
#[derive(Debug, Clone, PartialEq)]
pub struct Grant {
    pub id: String,
    pub secret: String,
    pub holder: String,
    pub tool: String,
    pub purpose: String,
    pub created_at: SystemTime,
    pub expires_at: SystemTime,
    pub revoked_at: Option<SystemTime>,
    pub revoked_reason: Option<String>,
    pub uses: i32,
    pub last_used_at: Option<SystemTime>,
}

impl Grant {
    fn from_row(row: &Row) -> Grant {
        Grant {
            id: row.get("id"),
            secret: row.get("secret"),
            holder: row.get("holder"),
            tool: row.get("tool"),
            purpose: row.get("purpose"),
            created_at: row.get("created_at"),
            expires_at: row.get("expires_at"),
            revoked_at: row.get("revoked_at"),
            revoked_reason: row.get("revoked_reason"),
            uses: row.get("uses"),
            last_used_at: row.get("last_used_at"),
        }
    }
}

/// Revokes live grants, those neither revoked nor expired; callers add
/// their filter after it.
const REVOKE: &str = "UPDATE agent_coffer.grants SET revoked_at = now(), revoked_reason = $1
                      WHERE revoked_at IS NULL AND expires_at > now()";

const COLUMNS: &str = "id, secret, holder, tool, purpose, created_at, expires_at, \
                       revoked_at, revoked_reason, uses, last_used_at";

/// The broker: it makes grants, redeems them for secrets and revokes them.
///
/// `Coffer<S>` is generic over the store, so the compiler builds one
/// version of it for the store the application picks.
pub struct Coffer<S> {
    store: S,
    pool: Pool,
}

impl<S: Store> Coffer<S> {
    /// A broker over `store`, keeping grants in the database `pool` reaches.
    /// The schema must be installed ([`crate::schema::migrate`]).
    pub fn new(store: S, pool: Pool) -> Coffer<S> {
        Coffer { store, pool }
    }

    pub fn store(&self) -> &S {
        &self.store
    }

    /// Lets one holder use one secret through one tool until the grant
    /// expires or is revoked. It does not read the secret: a secret is read
    /// only when a grant is redeemed.
    pub async fn grant(&self, req: &GrantRequest<'_>) -> Result<Grant, Error> {
        if !valid_name(req.secret) {
            return Err(Error::Invalid(format!(
                "{:?} is not a secret name: 1 to 255 letters, digits, _ or -",
                req.secret
            )));
        }
        for (what, value, max) in [
            ("holder", req.holder, 200),
            ("tool", req.tool, 200),
            ("purpose", req.purpose, 500),
        ] {
            if value.trim().is_empty() || value.len() > max {
                return Err(Error::Invalid(format!(
                    "a grant needs a {what} of 1 to {max} bytes"
                )));
            }
        }
        if req.ttl.is_zero() || req.ttl > MAX_TTL {
            return Err(Error::Invalid(format!(
                "a grant lasts more than nothing and at most {} minutes",
                MAX_TTL.as_secs() / 60
            )));
        }
        let conn = self.pool.get().await?;
        let row = conn
            .query_one(
                &format!(
                    "INSERT INTO agent_coffer.grants (secret, holder, tool, purpose, expires_at)
                     VALUES ($1, $2, $3, $4, now() + make_interval(secs => $5))
                     RETURNING {COLUMNS}"
                ),
                &[
                    &req.secret,
                    &req.holder,
                    &req.tool,
                    &req.purpose,
                    &req.ttl.as_secs_f64(),
                ],
            )
            .await?;
        Ok(Grant::from_row(&row))
    }

    /// Called by the tool, outside the agent, at the moment it uses the
    /// secret. If a live grant lets `holder` use `secret` through `tool`,
    /// counts the use and returns the secret with the grant, for the
    /// application's record. Otherwise [`Error::NoGrant`].
    ///
    /// The use is counted before the store is read, so a failed read still
    /// shows as an attempt.
    pub async fn redeem(
        &self,
        holder: &str,
        tool: &str,
        secret: &str,
    ) -> Result<(Secret, Grant), Error> {
        let conn = self.pool.get().await?;
        // The live grant that expires last, if there are several.
        let row = conn
            .query_opt(
                &format!(
                    "UPDATE agent_coffer.grants SET uses = uses + 1, last_used_at = now()
                     WHERE id = (
                         SELECT id FROM agent_coffer.grants
                         WHERE holder = $1 AND tool = $2 AND secret = $3
                           AND revoked_at IS NULL AND expires_at > now()
                         ORDER BY expires_at DESC LIMIT 1
                     )
                     RETURNING {COLUMNS}"
                ),
                &[&holder, &tool, &secret],
            )
            .await?;
        drop(conn);
        let Some(row) = row else {
            return Err(Error::NoGrant {
                holder: holder.to_string(),
                tool: tool.to_string(),
                secret: secret.to_string(),
            });
        };
        let grant = Grant::from_row(&row);
        let value = self.store.read(secret).await?;
        Ok((value, grant))
    }

    /// Revokes one grant. Returns false if it was already revoked, has
    /// expired or does not exist.
    pub async fn revoke(&self, id: &str, reason: &str) -> Result<bool, Error> {
        let conn = self.pool.get().await?;
        let n = conn
            .execute(&format!("{REVOKE} AND id = $2"), &[&reason, &id])
            .await?;
        Ok(n == 1)
    }

    /// Revokes every live grant of one holder, such as when its run ends or
    /// its agent is stopped. Returns how many it revoked.
    pub async fn revoke_holder(&self, holder: &str, reason: &str) -> Result<u64, Error> {
        let conn = self.pool.get().await?;
        let n = conn
            .execute(&format!("{REVOKE} AND holder = $2"), &[&reason, &holder])
            .await?;
        Ok(n)
    }

    /// Revokes every live grant there is. Returns how many it revoked.
    pub async fn revoke_all(&self, reason: &str) -> Result<u64, Error> {
        let conn = self.pool.get().await?;
        let n = conn.execute(REVOKE, &[&reason]).await?;
        Ok(n)
    }

    /// Every grant one holder was given, live or not, oldest first.
    pub async fn grants(&self, holder: &str) -> Result<Vec<Grant>, Error> {
        let conn = self.pool.get().await?;
        let rows = conn
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM agent_coffer.grants WHERE holder = $1
                     ORDER BY created_at, id"
                ),
                &[&holder],
            )
            .await?;
        Ok(rows.iter().map(Grant::from_row).collect())
    }
}
