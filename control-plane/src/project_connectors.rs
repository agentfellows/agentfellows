//! A project's own connectors (RFC 0070, section 2): a connector and its
//! provider, as armory's files, kept by the project beside the catalogue,
//! for a service the catalogue does not hold.
//!
//! Each save is a version that never changes. A version is checked as any
//! connector is before it is kept: its files parse, `Manifest::check`
//! finds nothing, and its recordings pass. No agent uses a version until
//! an admin approves it, as approving says where the connection's key may
//! be sent; a newer version waits for its own approval while the one
//! approved before stays the one in use.

use agent_armory::manifest::{Manifest, Provider};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};

/// The most bytes of a connector's file, or of its provider's.
pub const MAX_FILE_BYTES: usize = 512 << 10;

/// The most notes a version keeps, and the most characters of each.
const MAX_NOTES: usize = 200;
const MAX_NOTE: usize = 500;
const MAX_SOURCE: usize = 2000;

/// A version to save: the files, as `fella connectors draft` writes them
/// or as a person edited them.
#[derive(Debug, Clone, Deserialize)]
pub struct Save {
    pub connector: String,
    pub provider: String,
    /// What the draft said to check.
    #[serde(default)]
    pub notes: Vec<String>,
    /// Where it was drafted from, such as the description's address.
    #[serde(default)]
    pub source: Option<String>,
}

/// A version of a project's connector, as the API answers it.
#[derive(Debug, Clone, Serialize)]
pub struct Version {
    pub name: String,
    pub title: String,
    pub version: i32,
    /// The SHA-256 of the two files, which an approval names.
    pub digest: String,
    pub connector: String,
    pub provider: String,
    pub notes: Vec<String>,
    pub source: Option<String>,
    pub hosts: Vec<String>,
    pub actions: Vec<ActionSummary>,
    pub created_by: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub approved_by: Option<String>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub approved_at: Option<chrono::DateTime<chrono::Utc>>,
}

/// What an admin reads of each action before approving.
#[derive(Debug, Clone, Serialize)]
pub struct ActionSummary {
    pub name: String,
    pub about: String,
    pub level: String,
    pub public: bool,
    pub outside: bool,
}

/// Each action of `m`, as an admin reads it.
fn summaries(m: &Manifest) -> Vec<ActionSummary> {
    m.actions
        .iter()
        .map(|a| ActionSummary {
            name: a.name.clone(),
            about: a.about.clone(),
            level: match a.level {
                agent_armory::Level::Read => "read",
                agent_armory::Level::Write => "write",
                agent_armory::Level::Destructive => "destructive",
            }
            .into(),
            public: a.public,
            outside: a.outside,
        })
        .collect()
}

/// What to draft a connector from: an OpenAPI 3 description the person
/// chose, or a service's domain looked up in the APIs.guru directory.
/// Never an address: the server fetches only from the directory.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DraftFrom {
    #[serde(default)]
    pub description: Option<serde_json::Value>,
    /// A service's domain, such as `stripe.com`, in place of a description.
    #[serde(default)]
    pub domain: Option<String>,
    /// Which of the domain's APIs, when it lists several, such as `drive`.
    #[serde(default)]
    pub api: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    /// Operation ids or tags to draft; every operation when empty.
    #[serde(default)]
    pub only: Vec<String>,
    /// The service's address, when the description's is missing or not
    /// https.
    #[serde(default)]
    pub base: Option<String>,
}

/// A drafted connector, not saved: the files, what to check, and what an
/// admin will read of it.
#[derive(Debug, Clone, Serialize)]
pub struct Drafted {
    pub name: String,
    pub title: String,
    /// Where the description came from: its address in the directory.
    pub source: Option<String>,
    pub connector: String,
    pub provider: String,
    pub notes: Vec<String>,
    pub hosts: Vec<String>,
    pub actions: Vec<ActionSummary>,
}

/// Drafts a connector from a description, or from a domain looked up in
/// `directory`, as `fella connectors draft` does, and checks it as a save
/// would. Nothing is kept: the person reads it, then saves it. With no
/// directory, a domain is refused.
pub async fn draft(
    from: &DraftFrom,
    directory: Option<&agent_armory::directory::Directory>,
) -> Result<Drafted, Error> {
    let (description, source) = match (&from.description, &from.domain) {
        (Some(d), None) => (d.clone(), None),
        (None, Some(domain)) => {
            let directory = directory.ok_or_else(|| {
                Error::Invalid(
                    "this server looks no domain up: send the description instead".into(),
                )
            })?;
            let found = directory
                .find(domain, from.api.as_deref().filter(|a| !a.is_empty()))
                .await
                .map_err(Error::Invalid)?;
            let description = directory
                .description(&found)
                .await
                .map_err(Error::Invalid)?;
            (description, Some(found.url))
        }
        _ => {
            return Err(Error::Invalid(
                "give a description or a domain, one of them".into(),
            ));
        }
    };
    let options = agent_armory::draft::Options {
        name: from.name.clone().filter(|n| !n.is_empty()),
        category: from.category.clone().filter(|c| !c.is_empty()),
        only: from.only.clone(),
        base: from.base.clone().filter(|b| !b.is_empty()),
        source: source.clone(),
    };
    let mut d = agent_armory::draft::draft(&description, &options)
        .await
        .map_err(Error::Invalid)?;
    d.notes = fitted(d.notes);
    let (m, _) = checked(&Save {
        connector: d.connector_toml.clone(),
        provider: d.provider_toml.clone(),
        notes: d.notes.clone(),
        source: source.clone(),
    })
    .await?;
    Ok(Drafted {
        source,
        name: d.name,
        title: m.connector.title.clone(),
        hosts: m.connector.hosts.clone(),
        actions: summaries(&m),
        connector: d.connector_toml,
        provider: d.provider_toml,
        notes: d.notes,
    })
}

/// Notes cut to what a save keeps: each at most `MAX_NOTE` characters,
/// and past `MAX_NOTES` one line saying how many more there were.
fn fitted(notes: Vec<String>) -> Vec<String> {
    let total = notes.len();
    let mut out: Vec<String> = notes
        .into_iter()
        .take(if total > MAX_NOTES {
            MAX_NOTES - 1
        } else {
            total
        })
        .map(|n| match n.chars().count() > MAX_NOTE {
            true => n.chars().take(MAX_NOTE - 1).chain(['…']).collect(),
            false => n,
        })
        .collect();
    if total > MAX_NOTES {
        out.push(format!("and {} notes more", total - out.len()));
    }
    out
}

/// A project's connector as it is listed: its newest version, and the one
/// approved, when there is one.
#[derive(Debug, Clone, Serialize)]
pub struct Listed {
    pub name: String,
    pub title: String,
    pub latest: i32,
    pub approved: Option<i32>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// The connector and provider `save` holds, checked: each file parses,
/// the connector names its provider, `Manifest::check` finds nothing and
/// the recordings pass. Answers the manifest and provider, or every
/// problem found.
pub async fn checked(save: &Save) -> Result<(Manifest, Provider), Error> {
    let mut problems = Vec::new();
    for (what, text) in [("connector", &save.connector), ("provider", &save.provider)] {
        if text.len() > MAX_FILE_BYTES {
            problems.push(format!(
                "the {what} file is over {} KB",
                MAX_FILE_BYTES >> 10
            ));
        }
    }
    if save.notes.len() > MAX_NOTES || save.notes.iter().any(|n| n.chars().count() > MAX_NOTE) {
        problems.push(format!(
            "at most {MAX_NOTES} notes of {MAX_NOTE} characters each"
        ));
    }
    if save
        .source
        .as_ref()
        .is_some_and(|s| s.chars().count() > MAX_SOURCE)
    {
        problems.push(format!("source is at most {MAX_SOURCE} characters"));
    }
    if !problems.is_empty() {
        return Err(Error::Invalid(problems.join("; ")));
    }
    let m = Manifest::parse(&save.connector)
        .map_err(|e| Error::Invalid(format!("the connector file: {e}")))?;
    let p = Provider::parse(&save.provider)
        .map_err(|e| Error::Invalid(format!("the provider file: {e}")))?;
    if m.connector.provider != p.name {
        problems.push(format!(
            "the connector names the provider {}, and the provider file is {}",
            m.connector.provider, p.name
        ));
    }
    // An action the broker's own code runs exists only in the catalogue. A
    // piece's actions send their own requests, through the broker's proxy.
    let piece = m.connector.kind == agent_armory::manifest::Kind::Activepieces;
    for a in &m.actions {
        if a.request.is_none() && !piece {
            problems.push(format!(
                "{} has no request: a project's connector describes each request",
                a.name
            ));
        }
    }
    problems.extend(m.check(&p));
    if problems.is_empty() {
        problems.extend(agent_armory::recording::run(&m, &p).await);
    }
    if m.tests.is_empty() && !piece {
        problems.push("it has no recordings: each connector carries its tests".into());
    }
    match problems.is_empty() {
        true => Ok((m, p)),
        false => Err(Error::Invalid(problems.join("; "))),
    }
}

/// The names a project's connector may not take: the catalogue's
/// connectors, and the project's connections and MCP servers.
async fn name_taken(tx: &Transaction<'_>, project_id: &str, name: &str) -> Result<bool, Error> {
    if crate::connectors::all().iter().any(|c| c.name == name) {
        return Ok(true);
    }
    if crate::mcp::server(tx, project_id, name).await.is_ok() {
        return Ok(true);
    }
    let row = tx
        .query_opt(
            "SELECT 1 FROM agent_runtime.connections
             WHERE project_id::text = $1 AND name = $2",
            &[&project_id, &name],
        )
        .await?;
    Ok(row.is_some())
}

fn digest_of(save: &Save) -> String {
    let mut h = Sha256::new();
    // Each file's length first, so moving text from one to the other
    // changes the digest.
    for text in [&save.connector, &save.provider] {
        h.update((text.len() as u64).to_be_bytes());
        h.update(text.as_bytes());
    }
    format!("sha256:{:x}", h.finalize())
}

/// Saves `save` as a new connector, or with `expect_name` as the next
/// version of the project's connector of that name. A version the same as
/// the newest makes none, and answers the newest.
pub async fn save(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    expect_name: Option<&str>,
    save: &Save,
) -> Result<Version, Error> {
    let (m, _) = checked(save).await?;
    let name = m.connector.name.clone();
    if let Some(expected) = expect_name
        && expected != name
    {
        return Err(Error::Invalid(format!(
            "the connector file names {name}, not {expected}"
        )));
    }
    if !crate::connectors::valid_connection_name(&name) {
        return Err(Error::Invalid(format!(
            "{name:?} is not a connector's name here: 2 to 40 lower-case letters, digits and \
             underscores, starting with a letter"
        )));
    }
    crate::keys::project(tx, project_id).await?;
    // One save at a time for a name, so two never take the same number.
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('project connector ' || $1 || ' ' || $2))",
        &[&project_id, &name],
    )
    .await?;
    let newest = newest_number(tx, project_id, &name).await?;
    match (newest, expect_name) {
        (Some(_), None) => {
            return Err(Error::Exists(format!(
                "a connector {name}: save a new version of it instead"
            )));
        }
        (None, Some(_)) => {
            return Err(Error::NotFound(format!("the project's connector {name}")));
        }
        (None, None) if name_taken(tx, project_id, &name).await? => {
            return Err(Error::Exists(format!(
                "{name}: a connector of the catalogue, a connection or an MCP server has that name"
            )));
        }
        _ => {}
    }
    let digest = digest_of(save);
    if let Some(n) = newest {
        let same: Option<String> = tx
            .query_opt(
                "SELECT digest FROM agent_runtime.project_connectors
                 WHERE project_id::text = $1 AND name = $2 AND version = $3",
                &[&project_id, &name, &n],
            )
            .await?
            .map(|r| r.get(0));
        if same.as_deref() == Some(digest.as_str()) {
            return version(tx, project_id, &name, Some(n)).await;
        }
    }
    let number = newest.unwrap_or(0) + 1;
    let notes = json!(save.notes);
    tx.execute(
        "INSERT INTO agent_runtime.project_connectors
             (project_id, name, version, title, connector, provider, notes, source, digest, created_by)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
        &[
            &project_id,
            &name,
            &number,
            &m.connector.title,
            &save.connector,
            &save.provider,
            &notes,
            &save.source,
            &digest,
            &actor_text(actor),
        ],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "project_connector.saved".into(),
            target_kind: "project_connector".into(),
            target_id: name.clone(),
            data: audit::data(&json!({
                "version": number,
                "digest": digest,
                "hosts": m.connector.hosts,
            })),
        },
    )
    .await?;
    version(tx, project_id, &name, Some(number)).await
}

/// Approves `number`, a version of `name` whose files have `digest`: from
/// now on it is the version in use. A person's alone, checked by the
/// caller.
pub async fn approve(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    number: i32,
    digest: &str,
) -> Result<Version, Error> {
    let v = version(tx, project_id, name, Some(number)).await?;
    if v.digest != digest {
        return Err(Error::Conflict(format!(
            "version {number} of {name} has the digest {}, not {digest}: read it again",
            v.digest
        )));
    }
    if v.approved_at.is_some() {
        return Ok(v);
    }
    // Checked again: what passed when it was saved must still pass with
    // this release's rules.
    let (_, provider) = checked(&Save {
        connector: v.connector.clone(),
        provider: v.provider.clone(),
        notes: Vec::new(),
        source: None,
    })
    .await?;
    // Signing in with OAuth 2 needs a sign-in app per provider, which a
    // project's own connector cannot name yet.
    if matches!(provider.sign_in, agent_armory::manifest::SignIn::OAuth2(_)) {
        return Err(Error::Invalid(format!(
            "{name} signs in with OAuth 2: a project's own connector signs in with a key for \
             now, a bearer token or a key in a header or the query"
        )));
    }
    tx.execute(
        "UPDATE agent_runtime.project_connectors
         SET approved_by = $4, approved_at = now()
         WHERE project_id::text = $1 AND name = $2 AND version = $3",
        &[&project_id, &name, &number, &actor_text(actor)],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "project_connector.approved".into(),
            target_kind: "project_connector".into(),
            target_id: name.into(),
            data: audit::data(&json!({
                "version": number,
                "digest": digest,
                "hosts": v.hosts,
            })),
        },
    )
    .await?;
    version(tx, project_id, name, Some(number)).await
}

/// The keys the connector `name` takes, by their names in its manifest:
/// what removing it must remove from the store first.
pub async fn secrets<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Vec<String>, Error> {
    let v = version(c, project_id, name, None).await?;
    Ok(Manifest::parse(&v.connector)
        .map(|m| m.connector.secrets)
        .unwrap_or_default())
}

/// Refuses while the project has connections of `name` that a person
/// added: they would be left without a connector.
pub async fn refuse_while_connected<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<(), Error> {
    let others: Vec<String> = c
        .query(
            "SELECT name FROM agent_runtime.connections
             WHERE project_id::text = $1 AND connector = $2 ORDER BY name",
            &[&project_id, &name],
        )
        .await?
        .iter()
        .map(|r| r.get(0))
        .collect();
    match others.is_empty() {
        true => Ok(()),
        false => Err(Error::Conflict(format!(
            "{name} has the connections {}: remove them first",
            others.join(", ")
        ))),
    }
}

/// Removes every version of `name`, with its own connection's settings,
/// allowed actions and tools. Refused while connections of it that a
/// person added remain. A person's alone, checked by the caller, who
/// removes its keys first.
pub async fn remove(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
) -> Result<(), Error> {
    refuse_while_connected(tx, project_id, name).await?;
    tx.execute(
        "DELETE FROM agent_runtime.connector_settings WHERE project_id::text = $1 AND connector = $2",
        &[&project_id, &name],
    )
    .await?;
    tx.execute(
        "UPDATE agent_runtime.connection_application_actions SET actions = '{}', updated_at = now()
         WHERE project_id::text = $1 AND connection = $2",
        &[&project_id, &name],
    )
    .await?;
    tx.execute(
        "DELETE FROM agent_runtime.tools
         WHERE project_id::text = $1 AND kind = 'connector' AND name LIKE $2",
        &[&project_id, &format!("{name}.%")],
    )
    .await?;
    let removed = tx
        .execute(
            "DELETE FROM agent_runtime.project_connectors WHERE project_id::text = $1 AND name = $2",
            &[&project_id, &name],
        )
        .await?;
    if removed == 0 {
        return Err(Error::NotFound(format!("the project's connector {name}")));
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "project_connector.removed".into(),
            target_kind: "project_connector".into(),
            target_id: name.into(),
            data: String::new(),
        },
    )
    .await?;
    Ok(())
}

async fn newest_number<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Option<i32>, Error> {
    let row = c
        .query_one(
            "SELECT max(version) FROM agent_runtime.project_connectors
             WHERE project_id::text = $1 AND name = $2",
            &[&project_id, &name],
        )
        .await?;
    Ok(row.get(0))
}

/// Version `number` of `name`, or its newest.
pub async fn version<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
    number: Option<i32>,
) -> Result<Version, Error> {
    let missing = || match number {
        Some(n) => Error::NotFound(format!("version {n} of the project's connector {name}")),
        None => Error::NotFound(format!("the project's connector {name}")),
    };
    let number = match number {
        Some(n) => n,
        None => newest_number(c, project_id, name)
            .await?
            .ok_or_else(missing)?,
    };
    let row = c
        .query_opt(
            "SELECT title, connector, provider, notes, source, digest, created_by, created_at,
                    approved_by, approved_at
             FROM agent_runtime.project_connectors
             WHERE project_id::text = $1 AND name = $2 AND version = $3",
            &[&project_id, &name, &number],
        )
        .await?
        .ok_or_else(missing)?;
    let connector: String = row.get(1);
    // Kept only after it parsed, so it parses; a release that reads it
    // differently shows what it can.
    let m = Manifest::parse(&connector).ok();
    let notes: serde_json::Value = row.get(3);
    Ok(Version {
        name: name.into(),
        title: row.get(0),
        version: number,
        digest: row.get(5),
        provider: row.get(2),
        notes: serde_json::from_value(notes).unwrap_or_default(),
        source: row.get(4),
        hosts: m
            .as_ref()
            .map(|m| m.connector.hosts.clone())
            .unwrap_or_default(),
        actions: m.as_ref().map(summaries).unwrap_or_default(),
        connector,
        created_by: row.get(6),
        created_at: row.get(7),
        approved_by: row.get(8),
        approved_at: row.get(9),
    })
}

/// The approved version of `name` now in use, if any.
pub async fn approved<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Option<i32>, Error> {
    let row = c
        .query_one(
            "SELECT max(version) FROM agent_runtime.project_connectors
             WHERE project_id::text = $1 AND name = $2 AND approved_at IS NOT NULL",
            &[&project_id, &name],
        )
        .await?;
    Ok(row.get(0))
}

/// The approved version of `name` in use, read and parsed: its manifest
/// and provider. `None` when the project has no connector of that name,
/// or none approved.
pub async fn in_use<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Option<(Manifest, Provider)>, Error> {
    let row = c
        .query_opt(
            "SELECT connector, provider FROM agent_runtime.project_connectors
             WHERE project_id::text = $1 AND name = $2 AND approved_at IS NOT NULL
             ORDER BY version DESC LIMIT 1",
            &[&project_id, &name],
        )
        .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let connector: String = row.get(0);
    let provider: String = row.get(1);
    // It parsed when it was saved and approved; a release that reads it
    // differently refuses it, and a person saves it again.
    let m = Manifest::parse(&connector)
        .map_err(|e| Error::Invalid(format!("the project's connector {name}: {e}")))?;
    let p = Provider::parse(&provider)
        .map_err(|e| Error::Invalid(format!("the project's connector {name}: {e}")))?;
    Ok(Some((m, p)))
}

/// The names of the project's connectors with an approved version.
pub async fn approved_names<C: GenericClient>(
    c: &C,
    project_id: &str,
) -> Result<Vec<String>, Error> {
    let rows = c
        .query(
            "SELECT DISTINCT name FROM agent_runtime.project_connectors
             WHERE project_id::text = $1 AND approved_at IS NOT NULL ORDER BY name",
            &[&project_id],
        )
        .await?;
    Ok(rows.iter().map(|r| r.get(0)).collect())
}

/// The project's connectors, by name.
pub async fn list<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Listed>, Error> {
    let rows = c
        .query(
            "SELECT name,
                    (array_agg(title ORDER BY version DESC))[1],
                    max(version),
                    max(version) FILTER (WHERE approved_at IS NOT NULL),
                    max(greatest(created_at, coalesce(approved_at, created_at)))
             FROM agent_runtime.project_connectors
             WHERE project_id::text = $1
             GROUP BY name ORDER BY name",
            &[&project_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Listed {
            name: r.get(0),
            title: r.get(1),
            latest: r.get(2),
            approved: r.get(3),
            updated_at: r.get(4),
        })
        .collect())
}

/// An actor as one word: `person:<id>`, `key:<id>`.
fn actor_text(actor: &Actor) -> String {
    format!("{}:{}", actor.kind, actor.id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_cut_to_what_a_save_keeps() {
        let many: Vec<String> = (0..250).map(|i| format!("note {i}")).collect();
        let cut = fitted(many);
        assert_eq!(cut.len(), MAX_NOTES);
        assert_eq!(cut.last().unwrap(), "and 51 notes more");
        let long = fitted(vec!["x".repeat(900)]);
        assert_eq!(long[0].chars().count(), MAX_NOTE);
        assert_eq!(fitted(vec!["a".into()]), vec!["a".to_string()]);
    }
}
