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

use chrono::{DateTime, Duration, Utc};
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
    "approvals:read",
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
    "notifications:write",
    "audit:write",
    "settings:read",
    "briefs:read",
    "briefs:write",
    "connection_events:read",
    "connection_events:write",
    "plugins:read",
    "plugins:write",
    // Answers a question on a canvas (RFC 0074): a page's backend may hold
    // a key with this scope alone.
    "runs:answer",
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
    /// Who made it: a person, a key, or the server's own commands
    /// (RFC 0061).
    pub made_by: Actor,
    /// When a request with it was last answered, to the minute; `None`
    /// before its first.
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub last_used_at: Option<DateTime<Utc>>,
    /// When it stops working; `None` for a key that never expires.
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub expires_at: Option<DateTime<Utc>>,
    /// The key that replaced it when it was rotated. It works until it is
    /// revoked, so an application changes keys without stopping.
    pub replaced_by: Option<String>,
}

impl Key {
    /// Whether the key carries `scope`.
    pub fn allows(&self, scope: &str) -> bool {
        self.scopes.iter().any(|s| s == scope || s == EVERY_SCOPE)
    }

    /// Whether the key has expired by `now`.
    pub fn expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|at| at <= now)
    }
}

/// How often a key's `last_used_at` is written at most: a busy
/// application adds no write to each request.
const USED_EVERY_SECONDS: i64 = 60;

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
    "id::text, project_id::text, name, prefix, scopes, created_at, revoked_at,
     created_by_kind, created_by_id, last_used_at, expires_at, replaced_by::text";

fn scan_key(row: &tokio_postgres::Row) -> Key {
    Key {
        id: row.get(0),
        project_id: row.get(1),
        name: row.get(2),
        prefix: row.get(3),
        scopes: row.get(4),
        created_at: row.get(5),
        revoked_at: row.get(6),
        made_by: Actor {
            kind: row.get(7),
            id: row.get(8),
        },
        last_used_at: row.get(9),
        expires_at: row.get(10),
        replaced_by: row.get(11),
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

/// Makes a key for a project with these scopes, that never expires, and
/// records it. The secret in the answer is never kept.
pub async fn create_key(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    scopes: &[String],
) -> Result<NewKey, Error> {
    create_key_until(tx, actor, project_id, name, scopes, None).await
}

/// Makes a key that stops working at `expires_at`, or never when `None`
/// (RFC 0061), and records it. The secret in the answer is never kept.
pub async fn create_key_until(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    scopes: &[String],
    expires_at: Option<DateTime<Utc>>,
) -> Result<NewKey, Error> {
    if expires_at.is_some_and(|at| at <= Utc::now()) {
        return Err(Error::Invalid("a key's expiry is in the future".into()));
    }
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
             WHERE project_id = $1::text::uuid AND lower(name) = lower($2)
               AND revoked_at IS NULL AND replaced_by IS NULL",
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
                     (project_id, name, prefix, hash, scopes, created_by_kind, created_by_id, expires_at)
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8) RETURNING {KEY_COLUMNS}"
            ),
            &[
                &project_id,
                &name,
                &prefix,
                &hash(&secret),
                &scopes,
                &actor.kind,
                &actor.id,
                &expires_at,
            ],
        )
        .await?;
    let key = scan_key(&row);
    let event = audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "key.created".into(),
            target_kind: "key".into(),
            target_id: key.id.clone(),
            data: audit::data(&serde_json::json!({
                "name": key.name, "prefix": key.prefix, "scopes": key.scopes,
                "expires_at": key.expires_at.map(|at| crate::gojson::time(&at)),
            })),
        },
    )
    .await?;
    // A key that can make keys or change people can let someone in: the
    // admins hear of it (RFC 0061).
    if crate::admins::manages_access(&key.scopes) {
        let by = crate::admins::name_of(tx, actor).await?;
        crate::admins::tell(
            tx,
            project_id,
            &event,
            agent_herald::Severity::Action,
            &format!(
                "{by} made the key {}, which can change who may act",
                key.name
            ),
            &format!(
                "It carries {}. Revoke it on the API keys page if it should not exist.",
                if key.scopes.iter().any(|s| s == EVERY_SCOPE) {
                    "every scope".to_string()
                } else {
                    key.scopes.join(", ")
                }
            ),
        )
        .await?;
    }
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

/// Notes that a key was used now, at most once a minute for each key. A
/// write that fails costs the request nothing: the key was good.
pub async fn used<C: GenericClient>(c: &C, key: &Key) -> Result<(), Error> {
    let now = Utc::now();
    let stale = key
        .last_used_at
        .is_none_or(|at| now - at >= Duration::seconds(USED_EVERY_SECONDS));
    if stale {
        c.execute(
            "UPDATE agent_runtime.api_keys SET last_used_at = now() WHERE id::text = $1",
            &[&key.id],
        )
        .await?;
    }
    Ok(())
}

/// Rotates a key (RFC 0061): a new key with the same name, scopes and
/// length of life, whose secret is answered once. The old key is marked
/// replaced and keeps working until it is revoked, so an application
/// changes its key without stopping. Recorded as `key.created` and
/// `key.rotated`.
pub async fn rotate(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    id: &str,
) -> Result<NewKey, Error> {
    let old = tx
        .query_opt(
            &format!(
                "SELECT {KEY_COLUMNS} FROM agent_runtime.api_keys
                 WHERE id::text = $1 AND project_id = $2::text::uuid FOR UPDATE"
            ),
            &[&id, &project_id],
        )
        .await?
        .map(|row| scan_key(&row))
        .ok_or_else(|| Error::NotFound("key".into()))?;
    if old.revoked_at.is_some() {
        return Err(Error::Invalid(format!("{} was revoked", old.name)));
    }
    if old.replaced_by.is_some() {
        return Err(Error::Invalid(format!(
            "{} was rotated already: rotate its new key",
            old.name
        )));
    }
    // The new key lives as long as the old was given, from now.
    let expires_at = old
        .expires_at
        .map(|at| Utc::now() + (at - old.created_at).max(Duration::days(1)));
    // Marked replaced before the new key is made, so the new key may take
    // its name; then marked with the new key's id.
    tx.execute(
        "UPDATE agent_runtime.api_keys SET replaced_by = gen_random_uuid() WHERE id::text = $1",
        &[&old.id],
    )
    .await?;
    let made = create_key_until(tx, actor, project_id, &old.name, &old.scopes, expires_at).await?;
    tx.execute(
        "UPDATE agent_runtime.api_keys SET replaced_by = $2::text::uuid WHERE id::text = $1",
        &[&old.id, &made.key.id],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "key.rotated".into(),
            target_kind: "key".into(),
            target_id: old.id.clone(),
            data: audit::data(&serde_json::json!({
                "prefix": old.prefix, "replaced_by": made.key.id,
            })),
        },
    )
    .await?;
    Ok(made)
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
