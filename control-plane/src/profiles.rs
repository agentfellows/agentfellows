//! Provider profiles. A profile is an agent-workspace service and how to
//! reach it, and which of the service's upstream profiles its runs use
//! (agent-workspace RFC 0010): one service may front several providers,
//! each a profile here naming its upstream, or one, named by none. The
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
use tokio_postgres::{GenericClient, Transaction};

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
    /// The service's upstream profile its runs use; empty for the
    /// service's default.
    #[serde(default)]
    pub upstream: String,
    /// Every sandbox host its runs may go to, `service_url` first (RFC 0062,
    /// step 2). Given, its first is the profile's `service_url`; left out,
    /// the profile has `service_url` alone.
    #[serde(default)]
    pub hosts: Vec<String>,
    /// The models to offer an agent on this profile, the first for a new
    /// agent. An agent may name any other.
    #[serde(default)]
    pub models: Vec<String>,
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

/// The API key in the variable named first, for the service at the URL
/// named second: from the environment, unless a test supplies its own lookup.
pub type KeyLookup = Arc<dyn Fn(&str, &str) -> Option<String> + Send + Sync>;

/// Reads keys from the program's environment, each only for the services
/// `allowed` pairs it with: `VARIABLE=URL`, separated by commas. A profile
/// is written by an application, which could otherwise have any variable,
/// such as the database's password, sent to an address of its own.
pub fn env_keys(allowed: &str) -> KeyLookup {
    let allowed = services(allowed);
    Arc::new(move |name: &str, url: &str| {
        allowed
            .iter()
            .any(|(n, u)| n == name && u == url)
            .then(|| std::env::var(name).ok())
            .flatten()
    })
}

/// The pairs `VARIABLE=URL` in `allowed`, each URL without a trailing `/`.
fn services(allowed: &str) -> Vec<(String, String)> {
    allowed
        .split(',')
        .filter_map(|pair| pair.trim().split_once('='))
        .map(|(name, url)| (name.to_string(), url.trim_end_matches('/').to_string()))
        .collect()
}

/// The profile a new project starts with, made by `fella-server init`:
/// the one service `allowed` (`FELLA_SERVICES`) pairs with its key, so a
/// system's first agent can be made at once. It is called `name`, as the
/// model's provider is, or `Local`, and offers `models`, separated by
/// commas. With no service, or several, which to use is the person's choice, and
/// there is none.
pub fn first_profile(allowed: &str, name: Option<&str>, models: &str) -> Option<Profile> {
    match services(allowed).as_slice() {
        [(key_env, service_url)] => Some(Profile {
            name: name.unwrap_or("Local").to_string(),
            kind: KIND_COMPATIBLE.to_string(),
            service_url: service_url.clone(),
            key_env: key_env.clone(),
            models: models.split(',').map(str::to_string).collect(),
            ..Profile::default()
        }),
        _ => None,
    }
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

const COLUMNS: &str = "id::text, company_id::text, name, kind, service_url, key_env, created_at, upstream, more_hosts, models";

fn scan(row: &tokio_postgres::Row) -> Profile {
    let service_url: String = row.get(4);
    let more: Vec<String> = row.get(8);
    Profile {
        id: row.get(0),
        company_id: row.get(1),
        name: row.get(2),
        kind: row.get(3),
        hosts: std::iter::once(service_url.clone()).chain(more).collect(),
        service_url,
        key_env: row.get(5),
        created_at: row.get(6),
        upstream: row.get(7),
        models: row.get(9),
    }
}

impl Profile {
    /// The hosts after the first, as kept.
    fn more_hosts(&self) -> Vec<String> {
        self.hosts.iter().skip(1).cloned().collect()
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
        p: Profile,
    ) -> Result<Profile, Error> {
        let mut conn = self.pool.get().await?;
        let tx = conn.transaction().await?;
        let p = create_in(&tx, actor, company_id, p).await?;
        tx.commit().await?;
        Ok(p)
    }

    /// Changes a profile in place: its name, kind, service, key variable
    /// and upstream, as when a company's providers move to one service.
    /// Agents and tiers keep pointing at it. Audited as
    /// `provider_profile.changed` with the parts that changed.
    pub async fn change(
        &self,
        actor: &Actor,
        company_id: &str,
        id: &str,
        p: Profile,
    ) -> Result<Profile, Error> {
        let mut conn = self.pool.get().await?;
        let tx = conn.transaction().await?;
        let p = change_in(&tx, actor, company_id, id, p).await?;
        tx.commit().await?;
        Ok(p)
    }

    /// The company's profiles, by name.
    pub async fn list(&self, company_id: &str) -> Result<Vec<Profile>, Error> {
        let conn = self.pool.get().await?;
        list_in(&**conn, company_id).await
    }

    /// One profile.
    pub async fn get(&self, id: &str) -> Result<Profile, Error> {
        let conn = self.pool.get().await?;
        get_in(&**conn, id).await
    }
}

/// Adds a profile inside the caller's transaction, recorded as
/// `provider_profile.created`.
pub async fn create_in(
    tx: &Transaction<'_>,
    actor: &Actor,
    company_id: &str,
    mut p: Profile,
) -> Result<Profile, Error> {
    check(&mut p)?;
    // The caller's id when it chose one, as for groups and members:
    // an application keeping a copy uses the same.
    let id = if p.id.trim().is_empty() {
        None
    } else {
        Some(crate::org::client_id(&p.id)?)
    };
    let row = tx
            .query_one(
                "INSERT INTO provider_profiles (id, company_id, name, kind, service_url, key_env, created_by_kind, created_by_id, upstream, more_hosts, models)
                 VALUES (coalesce($8::text::uuid, gen_random_uuid()), $1::text::uuid, $2, $3, $4, $5, $6, $7, $9, $10, $11)
                 RETURNING id::text, company_id::text, created_at",
                &[&company_id, &p.name, &p.kind, &p.service_url, &p.key_env, &actor.kind, &actor.id, &id, &p.upstream, &p.more_hosts(), &p.models],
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
        tx,
        company_id,
        Entry {
            actor: actor.clone(),
            action: "provider_profile.created".into(),
            target_kind: "provider_profile".into(),
            target_id: p.id.clone(),
            data: audit::data(&serde_json::json!({
                "name": p.name, "kind": p.kind, "service_url": p.service_url, "key_env": p.key_env,
                "upstream": p.upstream, "hosts": p.hosts, "models": p.models,
            })),
        },
    )
    .await?;
    Ok(p)
}

/// Changes a profile inside the caller's transaction; see
/// [`Store::change`].
pub async fn change_in(
    tx: &Transaction<'_>,
    actor: &Actor,
    company_id: &str,
    id: &str,
    mut p: Profile,
) -> Result<Profile, Error> {
    let was = get_in(tx, id).await?;
    // A change that names no hosts keeps those after the first, behind
    // the service it names: a form that knows only the service drops none.
    if p.hosts.is_empty() {
        p.hosts = std::iter::once(p.service_url.clone())
            .chain(was.hosts.iter().skip(1).cloned())
            .collect();
    }
    // Models left out are kept too, for a client that does not know them.
    if p.models.is_empty() {
        p.models = was.models.clone();
    }
    check(&mut p)?;
    if was.company_id != company_id {
        return Err(Error::NotFound("provider profile".into()));
    }
    let changed: Vec<&str> = [
        ("name", was.name != p.name),
        ("kind", was.kind != p.kind),
        ("service_url", was.service_url != p.service_url),
        ("key_env", was.key_env != p.key_env),
        ("upstream", was.upstream != p.upstream),
        ("hosts", was.hosts != p.hosts),
        ("models", was.models != p.models),
    ]
    .into_iter()
    .filter_map(|(field, differs)| differs.then_some(field))
    .collect();
    if changed.is_empty() {
        return Ok(was);
    }
    let row = tx
        .query_one(
            &format!(
                "UPDATE provider_profiles
                     SET name = $3, kind = $4, service_url = $5, key_env = $6, upstream = $7, more_hosts = $8, models = $9
                     WHERE id::text = $1 AND company_id::text = $2
                     RETURNING {COLUMNS}"
            ),
            &[
                &id,
                &company_id,
                &p.name,
                &p.kind,
                &p.service_url,
                &p.key_env,
                &p.upstream,
                &p.more_hosts(),
                &p.models,
            ],
        )
        .await;
    let row = match row {
        Err(e) if e.code() == Some(&SqlState::UNIQUE_VIOLATION) => {
            return Err(Error::Exists(format!("a profile named {:?}", p.name)));
        }
        other => other?,
    };
    let now = scan(&row);
    audit::append(
        tx,
        company_id,
        Entry {
            actor: actor.clone(),
            action: "provider_profile.changed".into(),
            target_kind: "provider_profile".into(),
            target_id: now.id.clone(),
            data: audit::data(&serde_json::json!({ "name": now.name, "changed": changed })),
        },
    )
    .await?;
    Ok(now)
}

/// The company's profiles, by name, read with any client.
pub async fn list_in<C: GenericClient>(c: &C, company_id: &str) -> Result<Vec<Profile>, Error> {
    let rows = c
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM provider_profiles WHERE company_id = $1::text::uuid ORDER BY lower(name)"
                ),
                &[&company_id],
            )
            .await?;
    Ok(rows.iter().map(scan).collect())
}

/// One profile, read with any client.
pub async fn get_in<C: GenericClient>(c: &C, id: &str) -> Result<Profile, Error> {
    let row = c
        .query_opt(
            &format!("SELECT {COLUMNS} FROM provider_profiles WHERE id::text = $1"),
            &[&id],
        )
        .await?
        .ok_or_else(|| Error::NotFound("provider profile".into()))?;
    Ok(scan(&row))
}

/// Tidies a profile as written and checks each part.
fn check(p: &mut Profile) -> Result<(), Error> {
    p.name = p.name.trim().to_string();
    // The hosts, given or not: `service_url` is always the first.
    let tidy = |u: &str| u.trim().trim_end_matches('/').to_string();
    let mut hosts: Vec<String> = Vec::new();
    for host in p.hosts.iter().map(|u| tidy(u)) {
        if !hosts.contains(&host) {
            hosts.push(host);
        }
    }
    if hosts.is_empty() {
        hosts.push(tidy(&p.service_url));
    }
    if hosts.len() > MOST_HOSTS {
        return Err(Error::Invalid(format!(
            "a profile names at most {MOST_HOSTS} sandbox hosts"
        )));
    }
    p.service_url = hosts[0].clone();
    // The pool names its own hosts (RFC 0062, section 4a): it stands alone.
    let hosts = if p.service_url == crate::host_pool::POOL_URL {
        vec![p.service_url.clone()]
    } else {
        hosts
    };
    let pool = p.service_url == crate::host_pool::POOL_URL;
    if let Some(bad) = hosts.iter().find(|u| !pool && !reqwest_url_ok(u)) {
        return Err(Error::Invalid(format!(
            "a sandbox host's address must be http(s)://host:port, not {bad:?}"
        )));
    }
    p.hosts = hosts;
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
            "the key variable must be an environment variable name, such as AW_LOCAL_KEY".into(),
        ));
    }
    let url_ok = reqwest_url_ok(&p.service_url) || p.service_url == crate::host_pool::POOL_URL;
    if !url_ok {
        return Err(Error::Invalid(
            "the service URL must be http(s)://host:port".into(),
        ));
    }
    p.upstream = p.upstream.trim().to_string();
    let upstream_ok = p.upstream.len() <= 64
        && p.upstream
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if !upstream_ok {
        return Err(Error::Invalid(
            "the upstream is the service's profile name: letters, digits, - and _".into(),
        ));
    }
    let mut models: Vec<String> = Vec::new();
    for model in p.models.iter().map(|m| m.trim()) {
        if model.len() > 200 || model.contains([' ', ',']) {
            return Err(Error::Invalid(format!(
                "a model id has no spaces or commas, and at most 200 characters, not {model:?}"
            )));
        }
        if !model.is_empty() && !models.iter().any(|m| m == model) {
            models.push(model.to_string());
        }
    }
    if models.len() > MOST_MODELS {
        return Err(Error::Invalid(format!(
            "a profile offers at most {MOST_MODELS} models"
        )));
    }
    p.models = models;
    Ok(())
}

/// The most models one profile offers.
pub const MOST_MODELS: usize = 100;

/// The most sandbox hosts one profile names.
pub const MOST_HOSTS: usize = 20;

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

/// A certificate authority the server trusts for its sandbox hosts beside
/// the public ones (RFC 0062): one made inside a cluster, which no public
/// authority signs. Set once, when the server starts, from
/// `FELLA_SERVICES_CA`; `OnceLock` holds a value written once and read
/// from every task after.
static SERVICES_CA: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

/// Trusts the certificate authority in `pem` for every sandbox host, from
/// now on. Refuses text that holds no certificate.
pub fn trust_services_ca(pem: Vec<u8>) -> Result<(), Error> {
    const BEGIN: &[u8] = b"-----BEGIN CERTIFICATE-----";
    let has_certificate = pem.windows(BEGIN.len()).any(|w| w == BEGIN);
    if !has_certificate || reqwest::Certificate::from_pem(&pem).is_err() {
        return Err(Error::Invalid(
            "FELLA_SERVICES_CA holds no PEM certificate".into(),
        ));
    }
    SERVICES_CA
        .set(pem)
        .map_err(|_| Error::Invalid("the sandbox hosts' authority is set already".into()))
}

/// An HTTP client for asking sandbox hosts how they are, trusting the
/// authority `trust_services_ca` set, if any.
pub fn services_http() -> reqwest::Client {
    let mut builder = reqwest::Client::builder();
    // The pool's hosts' authority too, when the server has a pool.
    let pool_ca = crate::host_pool::get().and_then(|p| p.ca_pem());
    for pem in [SERVICES_CA.get().map(Vec::as_slice), pool_ca]
        .into_iter()
        .flatten()
    {
        if let Ok(root) = reqwest::Certificate::from_pem(pem) {
            builder = builder.add_root_certificate(root);
        }
    }
    builder.build().unwrap_or_default()
}

/// An agent-workspace client for the profile's first host, with the key
/// read through `keys`.
pub fn client(p: &Profile, keys: &KeyLookup) -> Result<agent_workspace::Client, Error> {
    client_at(p, &p.service_url, keys)
}

/// An agent-workspace client for one of the profile's hosts: each is
/// listed with the profile's key variable in `FELLA_SERVICES`.
pub fn client_at(
    p: &Profile,
    host: &str,
    keys: &KeyLookup,
) -> Result<agent_workspace::Client, Error> {
    // A pool host's key is its own, and its certificate the pool's.
    if p.service_url == crate::host_pool::POOL_URL {
        let pool = crate::host_pool::get().ok_or_else(|| {
            Error::Invalid(format!(
                "profile {:?} names the sandbox host pool, and this server has none: set FELLA_HETZNER_TOKEN",
                p.name
            ))
        })?;
        let key = pool.key_for(host);
        return match pool.ca_pem() {
            Some(pem) => agent_workspace::Client::with_root_certificate(host, &key, pem)
                .map_err(|e| Error::Invalid(format!("the pool's authority: {e}"))),
            None => Ok(agent_workspace::Client::new(host, &key)),
        };
    }
    match keys(&p.key_env, host) {
        Some(key) if !key.is_empty() => match SERVICES_CA.get() {
            Some(pem) => agent_workspace::Client::with_root_certificate(host, &key, pem)
                .map_err(|e| Error::Invalid(format!("the sandbox hosts' authority: {e}"))),
            None => Ok(agent_workspace::Client::new(host, &key)),
        },
        _ => Err(Error::Invalid(format!(
            "profile {:?}: the server has no key in {} for {}: set it, and list {}={} in FELLA_SERVICES",
            p.name, p.key_env, host, p.key_env, host
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hosts_authority_must_be_a_certificate() {
        assert!(trust_services_ca(b"not a certificate".to_vec()).is_err());
        assert!(trust_services_ca(Vec::new()).is_err());
    }

    #[test]
    fn a_client_needs_the_profiles_key() {
        let p = Profile {
            name: "Local".into(),
            service_url: "http://127.0.0.1:7171".into(),
            key_env: "AW_LOCAL_KEY".into(),
            ..Default::default()
        };
        let none: KeyLookup = Arc::new(|_: &str, _: &str| None);
        let err = client(&p, &none).unwrap_err();
        assert!(err.to_string().contains("no key in AW_LOCAL_KEY"), "{err}");
        let some: KeyLookup = Arc::new(|_: &str, _: &str| Some("a-key".into()));
        assert!(client(&p, &some).is_ok());
    }

    #[test]
    fn a_variable_is_read_only_for_its_service() {
        // PATH and HOME are set wherever the tests run.
        let keys = env_keys("PATH=http://127.0.0.1:7171/, OTHER=http://127.0.0.1:7172");
        assert!(keys("PATH", "http://127.0.0.1:7171").is_some());
        assert!(keys("PATH", "http://attacker.example").is_none());
        assert!(keys("PATH", "http://127.0.0.1:7172").is_none());
        assert!(keys("HOME", "http://127.0.0.1:7171").is_none());
        assert!(env_keys("")("PATH", "http://127.0.0.1:7171").is_none());
    }

    #[test]
    fn a_new_project_starts_with_its_one_service() {
        let p = first_profile(" AW_LOCAL_KEY=http://127.0.0.1:7181/ ", None, "").unwrap();
        assert_eq!(p.name, "Local");
        assert_eq!(p.kind, KIND_COMPATIBLE);
        assert_eq!(p.service_url, "http://127.0.0.1:7181");
        assert_eq!(p.key_env, "AW_LOCAL_KEY");
        // None to choose from, or several: no profile is made.
        assert!(first_profile("", None, "").is_none());
        let named = first_profile("A_KEY=http://127.0.0.1:7181", Some("DeepSeek"), "b,a").unwrap();
        assert_eq!((named.name.as_str(), named.models.len()), ("DeepSeek", 2));
        let two = "A_KEY=http://127.0.0.1:7181,B_KEY=http://127.0.0.1:7182";
        assert!(first_profile(two, None, "").is_none());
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
