//! Projects and the application's API keys (RFC 0001, The API). A key is
//! shown once, when it is made, and only its SHA-256 hash is kept: a key
//! is 32 random bytes, so a fast hash is enough, where a password would
//! need a slow one. Each key carries scopes, and every key made or revoked
//! is in the project's audit chain.
//!
//! The tables are in the `agent_runtime` schema (`schema`), named in full.
//! Each change is a function over the caller's transaction, so a caller
//! makes a project and its first key, or any other steps, together or not
//! at all; reads take any client.

use chrono::{DateTime, Utc};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};

/// The scopes a key may carry, as `resource:action`. More come with each
/// step of RFC 0001.
pub const SCOPES: &[&str] = &[
    "project:read",
    "keys:read",
    "keys:write",
    "audit:read",
    "people:read",
    "people:write",
    "org:read",
    "org:write",
    "agents:read",
    "agents:write",
    "runs:read",
    "runs:start",
    "files:read",
    "files:write",
    "runs:stop",
    "holds:read",
    "holds:write",
    "policy:read",
    "policy:write",
    "proposals:read",
    "connectors:read",
    "connectors:write",
    "connectors:call",
    "escalations:read",
    "escalations:write",
    "memory:read",
    "memory:write",
    "events:read",
    "events:write",
    "runs:import",
    "memory:import",
    "wakes:read",
    "wakes:write",
    "signals:send",
    "notices:write",
    "audit:write",
    "settings:read",
    "briefs:read",
    "briefs:write",
    "connection_events:read",
    "connection_events:write",
    "plugins:read",
    "plugins:write",
];

/// The scope that is every scope, those to come included: the project's
/// first key carries it, so a key made before the server gained a scope
/// is not left without it.
pub const EVERY_SCOPE: &str = "*";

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
        self.scopes.iter().any(|s| s == scope || s == EVERY_SCOPE)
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

/// Makes a project, its audit chain starting with `project.created`.
pub async fn create_project(
    tx: &Transaction<'_>,
    actor: &Actor,
    name: &str,
) -> Result<Project, Error> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err(Error::Invalid(
            "a project name is 1 to 100 characters".into(),
        ));
    }
    let row = tx
        .query_one(
            "INSERT INTO agent_runtime.projects (name) VALUES ($1)
             RETURNING id::text, name, created_at",
            &[&name],
        )
        .await?;
    let project = Project {
        id: row.get(0),
        name: row.get(1),
        created_at: row.get(2),
    };
    audit::append(
        tx,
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
    Ok(project)
}

/// The projects, oldest first. A local install has one.
pub async fn projects<C: GenericClient>(c: &C) -> Result<Vec<Project>, Error> {
    let rows = c
        .query(
            "SELECT id::text, name, created_at FROM agent_runtime.projects ORDER BY created_at, id",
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

/// One project.
pub async fn project<C: GenericClient>(c: &C, id: &str) -> Result<Project, Error> {
    let row = c
        .query_opt(
            "SELECT id::text, name, created_at FROM agent_runtime.projects WHERE id::text = $1",
            &[&id],
        )
        .await?
        .ok_or_else(|| Error::NotFound("project".into()))?;
    Ok(Project {
        id: row.get(0),
        name: row.get(1),
        created_at: row.get(2),
    })
}

/// Makes a key for a project with these scopes, and records it. The
/// secret in the answer is never kept.
pub async fn create_key(
    tx: &Transaction<'_>,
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
        if s != EVERY_SCOPE && !SCOPES.contains(&s.as_str()) {
            return Err(Error::Invalid(format!(
                "unknown scope {s:?} (known: {}, and {EVERY_SCOPE} for every one)",
                SCOPES.join(", ")
            )));
        }
    }
    let secret = new_secret()?;
    let prefix = secret[..KEY_START.len() + 8].to_string();
    // Checked first, so a refusal leaves the caller's transaction usable;
    // the unique index still guards two requests racing.
    project(tx, project_id).await?;
    let taken = tx
        .query_opt(
            "SELECT 1 FROM agent_runtime.api_keys
             WHERE project_id = $1::text::uuid AND lower(name) = lower($2) AND revoked_at IS NULL",
            &[&project_id, &name],
        )
        .await?;
    if taken.is_some() {
        return Err(Error::Exists(format!("a key named {name:?}")));
    }
    let row = tx
        .query_one(
            &format!(
                "INSERT INTO agent_runtime.api_keys
                     (project_id, name, prefix, hash, scopes, created_by_kind, created_by_id)
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7) RETURNING {KEY_COLUMNS}"
            ),
            &[
                &project_id,
                &name,
                &prefix,
                &hash(&secret),
                &scopes,
                &actor.kind,
                &actor.id,
            ],
        )
        .await?;
    let key = scan_key(&row);
    audit::append(
        tx,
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
    Ok(NewKey { key, secret })
}

/// The key a request presents, when it is one of ours and not revoked.
pub async fn verify<C: GenericClient>(c: &C, secret: &str) -> Result<Option<Key>, Error> {
    if !secret.starts_with(KEY_START) {
        return Ok(None);
    }
    let row = c
        .query_opt(
            &format!(
                "SELECT {KEY_COLUMNS} FROM agent_runtime.api_keys
                 WHERE hash = $1 AND revoked_at IS NULL"
            ),
            &[&hash(secret)],
        )
        .await?;
    Ok(row.as_ref().map(scan_key))
}

/// A project's keys, newest first, revoked ones included.
pub async fn keys<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Key>, Error> {
    let rows = c
        .query(
            &format!(
                "SELECT {KEY_COLUMNS} FROM agent_runtime.api_keys WHERE project_id = $1::text::uuid
                 ORDER BY created_at DESC, id"
            ),
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(scan_key).collect())
}

/// Revokes a key at once, and records it. Revoking twice changes nothing
/// the second time.
pub async fn revoke(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
) -> Result<Key, Error> {
    let row = tx
        .query_opt(
            &format!(
                "UPDATE agent_runtime.api_keys SET revoked_at = coalesce(revoked_at, now())
                 WHERE id::text = $1 AND project_id = $2::text::uuid RETURNING {KEY_COLUMNS}"
            ),
            &[&id, &project_id],
        )
        .await?
        .ok_or_else(|| Error::NotFound("key".into()))?;
    let key = scan_key(&row);
    audit::append(
        tx,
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
    Ok(key)
}

/// `af_` and 32 random bytes as lower-case hex.
fn new_secret() -> Result<String, Error> {
    token(KEY_START)
}

/// `start` and 32 random bytes as lower-case hex: a key, an invite or a
/// session, each told apart by how it starts.
pub(crate) fn token(start: &str) -> Result<String, Error> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| Error::Invalid(format!("no randomness: {e}")))?;
    Ok(format!("{start}{}", audit::hex(&bytes)))
}

/// What is kept of a token: its SHA-256.
pub(crate) fn hash(secret: &str) -> Vec<u8> {
    Sha256::digest(secret.as_bytes()).to_vec()
}

/// Replaces a key with a new one of the same name carrying every scope
/// ([`EVERY_SCOPE`]), and revokes the old: for a project's first key, made
/// before the server gained a scope. Recorded as the old key's revocation
/// and the new key's making.
pub async fn renew(tx: &Transaction<'_>, actor: &Actor, secret: &str) -> Result<NewKey, Error> {
    let old = verify(tx, secret)
        .await?
        .ok_or_else(|| Error::NotFound("a key that is not revoked".into()))?;
    revoke(tx, actor, &old.project_id, &old.id).await?;
    create_key(
        tx,
        actor,
        &old.project_id,
        &old.name,
        &[EVERY_SCOPE.to_string()],
    )
    .await
}
