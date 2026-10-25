//! Provider profiles. A profile is an agent-workspace service, started with
//! one upstream provider and its own price table, and how to reach it. The
//! service's API key is never stored: the profile names the environment
//! variable that holds it.
//!
//! The profiles live in the application's table `provider_profiles`, whose
//! definition is in the README.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use tokio_postgres::error::SqlState;

use crate::Error;
use crate::audit::{self, Actor, Entry};

/// The kinds of profile: Anthropic's API, or any API compatible with it.
pub const KIND_ANTHROPIC: &str = "anthropic";
pub const KIND_COMPATIBLE: &str = "compatible";

/// One provider profile.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Profile {
    /// Given by the server, or chosen by the caller when it creates one (a
    /// UUID).
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub company_id: String,
    pub name: String,
    pub kind: String,
    pub service_url: String,
    pub key_env: String,
    #[serde(
        serialize_with = "crate::time::serialize",
        skip_deserializing,
        default = "epoch"
    )]
    pub created_at: DateTime<Utc>,
}

fn epoch() -> DateTime<Utc> {
    DateTime::UNIX_EPOCH
}

/// Where a profile's API key comes from: the environment, unless a test
/// supplies its own lookup.
pub type KeyLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Reads keys from the program's environment.
pub fn env_keys() -> KeyLookup {
    Arc::new(|name: &str| std::env::var(name).ok())
}

/// An environment variable name: capitals, digits and underscores, not
/// starting with a digit.
fn is_env_name(s: &str) -> bool {
    let mut chars = s.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

/// Reads and creates profiles.
#[derive(Clone)]
pub struct Store {
    pool: Pool,
}

const COLUMNS: &str = "id::text, company_id::text, name, kind, service_url, key_env, created_at";

fn scan(row: &tokio_postgres::Row) -> Profile {
    Profile {
        id: row.get(0),
        company_id: row.get(1),
        name: row.get(2),
        kind: row.get(3),
        service_url: row.get(4),
        key_env: row.get(5),
        created_at: row.get(6),
    }
}

impl Store {
    pub fn new(pool: Pool) -> Store {
        Store { pool }
    }

    /// Adds a profile and records it in the audit log.
    pub async fn create(
        &self,
        actor: &Actor,
        company_id: &str,
        mut p: Profile,
    ) -> Result<Profile, Error> {
        p.name = p.name.trim().to_string();
        p.service_url = p.service_url.trim().trim_end_matches('/').to_string();
        if p.name.is_empty() || p.name.len() > 60 {
            return Err(Error::Invalid(
                "a profile name is 1 to 60 characters".into(),
            ));
        }
        if p.kind != KIND_ANTHROPIC && p.kind != KIND_COMPATIBLE {
            return Err(Error::Invalid(format!(
                "kind must be {KIND_ANTHROPIC:?} or {KIND_COMPATIBLE:?}"
            )));
        }
        if !is_env_name(&p.key_env) {
            return Err(Error::Invalid(
                "the key variable must be an environment variable name, such as AW_LOCAL_KEY"
                    .into(),
            ));
        }
        let url_ok = reqwest_url_ok(&p.service_url);
        if !url_ok {
            return Err(Error::Invalid(
                "the service URL must be http(s)://host:port".into(),
            ));
        }
        // The caller's id when it chose one, as for groups and members:
        // an application keeping a copy uses the same.
        let id = if p.id.trim().is_empty() {
            None
        } else {
            Some(crate::org::client_id(&p.id)?)
        };
        let mut conn = self.pool.get().await?;
        let tx = conn.transaction().await?;
        let row = tx
            .query_one(
                "INSERT INTO provider_profiles (id, company_id, name, kind, service_url, key_env, created_by_kind, created_by_id)
                 VALUES (coalesce($8::text::uuid, gen_random_uuid()), $1::text::uuid, $2, $3, $4, $5, $6, $7)
                 RETURNING id::text, company_id::text, created_at",
                &[&company_id, &p.name, &p.kind, &p.service_url, &p.key_env, &actor.kind, &actor.id, &id],
            )
            .await;
        let row = match row {
            Err(e) if e.code() == Some(&SqlState::UNIQUE_VIOLATION) => {
                return Err(Error::Exists(format!(
                    "a profile named {:?}, or with that id",
                    p.name
                )));
            }
            other => other?,
        };
        p.id = row.get(0);
        p.company_id = row.get(1);
        p.created_at = row.get(2);
        audit::append(
            &tx,
            company_id,
            Entry {
                actor: actor.clone(),
                action: "provider_profile.created".into(),
                target_kind: "provider_profile".into(),
                target_id: p.id.clone(),
                data: audit::data(&serde_json::json!({
                    "name": p.name, "kind": p.kind, "service_url": p.service_url, "key_env": p.key_env,
                })),
            },
        )
        .await?;
        tx.commit().await?;
        Ok(p)
    }

    /// The company's profiles, by name.
    pub async fn list(&self, company_id: &str) -> Result<Vec<Profile>, Error> {
        let conn = self.pool.get().await?;
        let rows = conn
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM provider_profiles WHERE company_id = $1::text::uuid ORDER BY lower(name)"
                ),
                &[&company_id],
            )
            .await?;
        Ok(rows.iter().map(scan).collect())
    }

    /// One profile.
    pub async fn get(&self, id: &str) -> Result<Profile, Error> {
        let conn = self.pool.get().await?;
        let row = conn
            .query_opt(
                &format!("SELECT {COLUMNS} FROM provider_profiles WHERE id::text = $1"),
                &[&id],
            )
            .await?
            .ok_or_else(|| Error::NotFound("provider profile".into()))?;
        Ok(scan(&row))
    }
}

/// Whether a URL is http(s)://host with an optional port and path.
fn reqwest_url_ok(s: &str) -> bool {
    let rest = s
        .strip_prefix("http://")
        .or_else(|| s.strip_prefix("https://"));
    match rest {
        Some(rest) => {
            let host = rest.split('/').next().unwrap_or("");
            !host.is_empty() && !host.starts_with(':')
        }
        None => false,
    }
}

/// An agent-workspace client for the profile's service, with the key read
/// through `keys`.
pub fn client(p: &Profile, keys: &KeyLookup) -> Result<agent_workspace::Client, Error> {
    match keys(&p.key_env) {
        Some(key) if !key.is_empty() => Ok(agent_workspace::Client::new(&p.service_url, &key)),
        _ => Err(Error::Invalid(format!(
            "profile {:?}: {} is not set in the control plane's environment",
            p.name, p.key_env
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_needs_the_profiles_key() {
        let p = Profile {
            name: "Local".into(),
            service_url: "http://127.0.0.1:7171".into(),
            key_env: "AW_LOCAL_KEY".into(),
            ..Default::default()
        };
        let none: KeyLookup = Arc::new(|_: &str| None);
        let err = client(&p, &none).unwrap_err();
        assert!(err.to_string().contains("AW_LOCAL_KEY is not set"), "{err}");
        let some: KeyLookup = Arc::new(|_: &str| Some("a-key".into()));
        assert!(client(&p, &some).is_ok());
    }

    #[test]
    fn env_names_and_urls_are_checked() {
        assert!(is_env_name("AW_LOCAL_KEY") && is_env_name("_X1"));
        assert!(!is_env_name("aw_key") && !is_env_name("1X") && !is_env_name(""));
        assert!(
            reqwest_url_ok("http://127.0.0.1:7171") && reqwest_url_ok("https://aw.example.com/x")
        );
        assert!(
            !reqwest_url_ok("ftp://x")
                && !reqwest_url_ok("http://")
                && !reqwest_url_ok("127.0.0.1")
        );
    }
}
