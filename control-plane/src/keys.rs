//! Projects and the application's API keys (RFC 0001, The API). A key is
//! shown once, when it is made, and only its SHA-256 hash is kept: a key
//! is 32 random bytes, so a fast hash is enough, where a password would
//! need a slow one. Each key carries scopes, and every key made or revoked
//! is in the project's audit chain.
//!
//! The tables are in the `agent_runtime` schema (`schema`), found through
//! the connection's `search_path`.

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio_postgres::error::SqlState;

use crate::Error;
use crate::audit::{self, Actor, Entry};

/// The scopes a key may carry, as `resource:action`. More come with each
/// step of RFC 0001.
pub const SCOPES: &[&str] = &["project:read", "keys:read", "keys:write", "audit:read"];

/// What every key starts with, so one found in a log or a repository is
/// recognised as ours.
const KEY_START: &str = "af_";

/// A project.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Project {
    pub id: String,
    pub name: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
}

/// A key, as lists show it: never its secret.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Key {
    pub id: String,
    pub project_id: String,
    pub name: String,
    /// The first characters of the key, enough to tell keys apart.
    pub prefix: String,
    pub scopes: Vec<String>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub revoked_at: Option<DateTime<Utc>>,
}

impl Key {
    /// Whether the key carries `scope`.
    pub fn allows(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope)
    }
}

/// A key just made, with its secret: the only time the secret exists
/// outside the application that holds it.
pub struct NewKey {
    pub key: Key,
    pub secret: String,
}

// Written by hand so a debug print never shows the secret.
impl std::fmt::Debug for NewKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NewKey")
            .field("key", &self.key)
            .field("secret", &"[hidden]")
            .finish()
    }
}

/// Reads and changes projects and keys.
#[derive(Clone)]
pub struct Store {
    pool: Pool,
}

const KEY_COLUMNS: &str =
    "id::text, project_id::text, name, prefix, scopes, created_at, revoked_at";

fn scan_key(row: &tokio_postgres::Row) -> Key {
    Key {
        id: row.get(0),
        project_id: row.get(1),
        name: row.get(2),
        prefix: row.get(3),
        scopes: row.get(4),
        created_at: row.get(5),
        revoked_at: row.get(6),
    }
}

impl Store {
    pub fn new(pool: Pool) -> Store {
        Store { pool }
    }

    /// Makes a project, its audit chain starting with `project.created`.
    pub async fn create_project(&self, actor: &Actor, name: &str) -> Result<Project, Error> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 100 {
            return Err(Error::Invalid(
                "a project name is 1 to 100 characters".into(),
            ));
        }
        let mut conn = self.pool.get().await?;
        let tx = conn.transaction().await?;
        let row = tx
            .query_one(
                "INSERT INTO projects (name) VALUES ($1) RETURNING id::text, name, created_at",
                &[&name],
            )
            .await?;
        let project = Project {
            id: row.get(0),
            name: row.get(1),
            created_at: row.get(2),
        };
        audit::append(
            &tx,
            &project.id,
            Entry {
                actor: actor.clone(),
                action: "project.created".into(),
                target_kind: "project".into(),
                target_id: project.id.clone(),
                data: audit::data(&serde_json::json!({ "name": project.name })),
            },
        )
        .await?;
        tx.commit().await?;
        Ok(project)
    }

    /// The projects, oldest first. A local install has one.
    pub async fn projects(&self) -> Result<Vec<Project>, Error> {
        let conn = self.pool.get().await?;
        let rows = conn
            .query(
                "SELECT id::text, name, created_at FROM projects ORDER BY created_at, id",
                &[],
            )
            .await?;
        Ok(rows
            .iter()
            .map(|r| Project {
                id: r.get(0),
                name: r.get(1),
                created_at: r.get(2),
            })
            .collect())
    }

    /// Makes a key for a project with these scopes, and records it. The
    /// secret in the answer is never kept.
    pub async fn create_key(
        &self,
        actor: &Actor,
        project_id: &str,
        name: &str,
        scopes: &[String],
    ) -> Result<NewKey, Error> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 60 {
            return Err(Error::Invalid("a key name is 1 to 60 characters".into()));
        }
        if scopes.is_empty() {
            return Err(Error::Invalid("a key needs at least one scope".into()));
        }
        for s in scopes {
            if !SCOPES.contains(&s.as_str()) {
                return Err(Error::Invalid(format!(
                    "unknown scope {s:?} (known: {})",
                    SCOPES.join(", ")
                )));
            }
        }
        let secret = new_secret()?;
        let prefix = secret[..KEY_START.len() + 8].to_string();
        let mut conn = self.pool.get().await?;
        let tx = conn.transaction().await?;
        let row = tx
            .query_one(
                &format!(
                    "INSERT INTO api_keys (project_id, name, prefix, hash, scopes, created_by_kind, created_by_id)
                     VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7) RETURNING {KEY_COLUMNS}"
                ),
                &[&project_id, &name, &prefix, &hash(&secret), &scopes, &actor.kind, &actor.id],
            )
            .await;
        let key = match row {
            Err(e) if e.code() == Some(&SqlState::UNIQUE_VIOLATION) => {
                return Err(Error::Exists(format!("a key named {name:?}")));
            }
            Err(e) if e.code() == Some(&SqlState::FOREIGN_KEY_VIOLATION) => {
                return Err(Error::NotFound("project".into()));
            }
            other => scan_key(&other?),
        };
        audit::append(
            &tx,
            project_id,
            Entry {
                actor: actor.clone(),
                action: "key.created".into(),
                target_kind: "key".into(),
                target_id: key.id.clone(),
                data: audit::data(&serde_json::json!({
                    "name": key.name, "prefix": key.prefix, "scopes": key.scopes,
                })),
            },
        )
        .await?;
        tx.commit().await?;
        Ok(NewKey { key, secret })
    }

    /// The key a request presents, when it is one of ours and not revoked.
    pub async fn verify(&self, secret: &str) -> Result<Option<Key>, Error> {
        if !secret.starts_with(KEY_START) {
            return Ok(None);
        }
        let conn = self.pool.get().await?;
        let row = conn
            .query_opt(
                &format!(
                    "SELECT {KEY_COLUMNS} FROM api_keys WHERE hash = $1 AND revoked_at IS NULL"
                ),
                &[&hash(secret)],
            )
            .await?;
        Ok(row.as_ref().map(scan_key))
    }

    /// A project's keys, newest first, revoked ones included.
    pub async fn keys(&self, project_id: &str) -> Result<Vec<Key>, Error> {
        let conn = self.pool.get().await?;
        let rows = conn
            .query(
                &format!(
                    "SELECT {KEY_COLUMNS} FROM api_keys WHERE project_id = $1::text::uuid
                     ORDER BY created_at DESC, id"
                ),
                &[&project_id],
            )
            .await?;
        Ok(rows.iter().map(scan_key).collect())
    }

    /// Revokes a key at once, and records it. Revoking twice changes
    /// nothing the second time.
    pub async fn revoke(&self, actor: &Actor, project_id: &str, id: &str) -> Result<Key, Error> {
        let mut conn = self.pool.get().await?;
        let tx = conn.transaction().await?;
        let row = tx
            .query_opt(
                &format!(
                    "UPDATE api_keys SET revoked_at = coalesce(revoked_at, now())
                     WHERE id::text = $1 AND project_id = $2::text::uuid RETURNING {KEY_COLUMNS}"
                ),
                &[&id, &project_id],
            )
            .await?
            .ok_or_else(|| Error::NotFound("key".into()))?;
        let key = scan_key(&row);
        audit::append(
            &tx,
            project_id,
            Entry {
                actor: actor.clone(),
                action: "key.revoked".into(),
                target_kind: "key".into(),
                target_id: key.id.clone(),
                data: audit::data(&serde_json::json!({ "prefix": key.prefix })),
            },
        )
        .await?;
        tx.commit().await?;
        Ok(key)
    }
}

/// `af_` and 32 random bytes as lower-case hex.
fn new_secret() -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Invalid(format!("no randomness: {e}")))?;
    Ok(format!("{KEY_START}{}", audit::hex(&bytes)))
}

fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}
