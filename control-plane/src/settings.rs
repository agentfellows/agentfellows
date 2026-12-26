//! A project's settings as one document (RFC 0024): read whole, with no
//! secret in it and the secrets it needs named; checked against the
//! project as a dry run that says each change; applied in one transaction.
//!
//! Each section is what its own route reads and is changed through that
//! route's own function, so the document follows the routes. Lists of
//! named things (connections, profiles, tiers, tools) are merged: what the
//! document names is added or changed, what it leaves out is kept. The
//! rest is replaced as its route replaces it.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::agents::{self, DecideWith};
use crate::audit::{self, Actor, Entry};
use crate::escalations::{self, Limits, Policies};
use crate::people::Person;
use crate::wake_settings::{self, WakeSettings};
use crate::{connectors, gateway, memory, notices, profiles, proposals, tiers, upkeep};

/// The document's version: one with a higher one is refused.
pub const VERSION: u64 = 1;

/// The sections, in the order they are read and applied: connections
/// before the tools decided, as a tool belongs to a connection.
pub const SECTIONS: &[&str] = &[
    "wake",
    "warm",
    "canvas",
    "escalation",
    "policy",
    "memory",
    "models",
    "connections",
    "decide_with",
    "you",
];

/// What reading needs beyond the database.
pub struct Reading<'a> {
    pub project_id: &'a str,
    /// The person reading, whose own settings are `you`; none for a key.
    pub person: Option<&'a Person>,
    /// The broker's key names, to say which secrets are set; none when
    /// the broker could not be asked.
    pub secret_names: Option<&'a [String]>,
    /// The server's version, written in the document.
    pub server: &'a str,
}

/// The project's settings as one document.
pub async fn read<C: GenericClient>(c: &C, r: &Reading<'_>) -> Result<Value, Error> {
    let mut sections = Map::new();
    for name in SECTIONS {
        if let Some(v) = read_section(c, r, name).await? {
            sections.insert((*name).to_string(), v);
        }
    }
    Ok(json!({
        "agentfellows_settings": VERSION,
        "exported_at": crate::gojson::time(&chrono::Utc::now()),
        "server": r.server,
        "sections": sections,
    }))
}

async fn read_section<C: GenericClient>(
    c: &C,
    r: &Reading<'_>,
    name: &str,
) -> Result<Option<Value>, Error> {
    let p = r.project_id;
    let v = match name {
        "wake" => to_json(&wake_settings::get(c, p).await?)?,
        "warm" => to_json(&crate::warm::settings(c, p).await?)?,
        "canvas" => to_json(&crate::canvases::settings(c, p).await?)?,
        "escalation" => {
            let (policies, limits) = escalations::settings(c, p).await?;
            to_json(&EscalationDoc { limits, policies })?
        }
        "policy" => gateway::policy(c, p).await?,
        "memory" => json!({ "tokens": memory::tokens(c, p).await? }),
        "models" => to_json(&models(c, p).await?)?,
        "connections" => to_json(&connections(c, p, r.secret_names).await?)?,
        "decide_with" => to_json(&decided(c, p).await?)?,
        "you" => match r.person {
            Some(person) => to_json(&notices::settings(c, &person.id).await?)?,
            None => return Ok(None),
        },
        other => return Err(Error::Invalid(format!("no section {other}"))),
    };
    Ok(Some(v))
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct EscalationDoc {
    limits: Limits,
    policies: Policies,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MemoryDoc {
    tokens: i32,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ModelsDoc {
    #[serde(default)]
    profiles: Vec<ProfileDoc>,
    #[serde(default)]
    tiers: Vec<TierDoc>,
}

/// A provider profile, named rather than by id, so a document moves to a
/// project where the same profile has another id.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileDoc {
    name: String,
    kind: String,
    service_url: String,
    key_env: String,
    #[serde(default)]
    upstream: String,
}

/// A tier, naming its profile.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TierDoc {
    tier: i16,
    model: String,
    profile: String,
    harness: String,
    #[serde(default)]
    thinking: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ConnectionDoc {
    name: String,
    connector: String,
    #[serde(default)]
    keys_from: Option<String>,
    #[serde(default)]
    settings: Map<String, Value>,
    limits: LimitsDoc,
    #[serde(default)]
    application_actions: Vec<String>,
    /// What it needs that the document cannot carry; read, never applied.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    needs: Vec<Need>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct LimitsDoc {
    per_run: i32,
    per_day: i32,
}

/// A secret a connection needs, and whether the project has it: `None`
/// when the broker could not be asked.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Need {
    pub secret: String,
    pub set: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DecideDoc {
    tool: String,
    with: DecideWith,
}

async fn models<C: GenericClient>(c: &C, project_id: &str) -> Result<ModelsDoc, Error> {
    let list = profiles::list_in(c, project_id).await?;
    let name_of = |id: &str| {
        list.iter()
            .find(|p| p.id == id)
            .map(|p| p.name.clone())
            .unwrap_or_default()
    };
    let tiers = tiers::list_in(c, project_id)
        .await?
        .into_iter()
        .map(|t| TierDoc {
            tier: t.tier,
            model: t.model,
            profile: name_of(&t.profile_id),
            harness: t.harness,
            thinking: t.thinking,
        })
        .collect();
    let profiles = list
        .iter()
        .map(|p| ProfileDoc {
            name: p.name.clone(),
            kind: p.kind.clone(),
            service_url: p.service_url.clone(),
            key_env: p.key_env.clone(),
            upstream: p.upstream.clone(),
        })
        .collect();
    Ok(ModelsDoc { profiles, tiers })
}

async fn connections<C: GenericClient>(
    c: &C,
    project_id: &str,
    names: Option<&[String]>,
) -> Result<Vec<ConnectionDoc>, Error> {
    let mut out = Vec::new();
    for k in connectors::connections(c, project_id).await? {
        let connector = connectors::find_in(c, project_id, &k.connector).await?;
        let limits = upkeep::limits(c, project_id, &k.name).await?;
        out.push(ConnectionDoc {
            settings: connectors::settings_of(c, project_id, &k.name, &connector).await?,
            limits: LimitsDoc {
                per_run: limits.per_run,
                per_day: limits.per_day,
            },
            application_actions: connectors::application_actions(c, project_id, &k.name).await?,
            needs: needs(project_id, &k, &connector, names),
            name: k.name,
            connector: k.connector,
            keys_from: k.keys_from,
        });
    }
    Ok(out)
}

/// The secrets a connection keeps under its own name; one using another's
/// keys keeps none.
fn needs(
    project_id: &str,
    k: &connectors::Connection,
    c: &connectors::Connector,
    names: Option<&[String]>,
) -> Vec<Need> {
    if k.keys_from.is_some() {
        return Vec::new();
    }
    c.secrets
        .iter()
        .map(|s| {
            let stored = connectors::stored_secret_name(project_id, k.keys(), &c.name, s);
            Need {
                secret: (*s).to_string(),
                set: names.map(|n| n.contains(&stored)),
            }
        })
        .collect()
}

async fn decided<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<DecideDoc>, Error> {
    Ok(agents::tools(c, project_id)
        .await?
        .into_iter()
        .filter(|t| t.needs_approval)
        .map(|t| DecideDoc {
            tool: t.name,
            with: t.decide_with,
        })
        .collect())
}

/// A document's sections, after its version is checked: a newer one is
/// refused, saying what it needs.
pub fn sections_of(document: &Value) -> Result<&Map<String, Value>, Error> {
    let version = document["agentfellows_settings"].as_u64().ok_or_else(|| {
        Error::Invalid("a settings document has agentfellows_settings, its version".into())
    })?;
    if version > VERSION {
        return Err(Error::Invalid(format!(
            "this document is version {version} of the settings; this server reads up to version {VERSION}: update the server to read it"
        )));
    }
    document["sections"]
        .as_object()
        .ok_or_else(|| Error::Invalid("a settings document has its sections".into()))
}

/// One change a document would make, at a JSON pointer in its section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Change {
    pub path: String,
    pub before: Value,
    pub after: Value,
}

#[derive(Debug, Serialize)]
pub struct SectionChanges {
    pub name: String,
    pub changes: Vec<Change>,
}

/// A key the document's project had for a connection, and this project
/// lacks: `set` is `false`, or `None` when the broker could not be asked.
#[derive(Debug, Serialize)]
pub struct Missing {
    pub connection: String,
    pub secret: String,
    pub set: Option<bool>,
}

/// What applying a document would do.
#[derive(Debug, Serialize)]
pub struct DryRun {
    pub sections: Vec<SectionChanges>,
    pub needs: Vec<Missing>,
    /// Sections this server does not know, left out.
    pub unknown: Vec<String>,
    /// Tools the document decides that the project's catalog lacks, left
    /// out.
    pub skipped: Vec<String>,
    /// Applying always takes the person's passkey.
    pub needs_passkey: bool,
}

/// What applying the document would change, against the project as it is,
/// read as `r` reads it.
pub async fn dry_run<C: GenericClient>(
    c: &C,
    r: &Reading<'_>,
    document: &Value,
) -> Result<DryRun, Error> {
    let given = sections_of(document)?;
    let mut out = DryRun {
        sections: Vec::new(),
        needs: Vec::new(),
        unknown: given
            .keys()
            .filter(|k| !SECTIONS.contains(&k.as_str()))
            .cloned()
            .collect(),
        skipped: Vec::new(),
        needs_passkey: true,
    };
    for name in SECTIONS {
        let Some(after) = given.get(*name) else {
            continue;
        };
        let Some(before) = read_section(c, r, name).await? else {
            continue;
        };
        let changes = match *name {
            "models" => {
                let after = normal::<ModelsDoc>(name, after)?;
                let before: ModelsDoc = from_json(name, &before)?;
                let mut changes = Vec::new();
                merge_diff(
                    "/profiles",
                    &keyed(&before.profiles, |p| p.name.clone())?,
                    &keyed(&after.profiles, |p| p.name.clone())?,
                    &mut changes,
                );
                merge_diff(
                    "/tiers",
                    &keyed(&before.tiers, |t| format!("T{}", t.tier))?,
                    &keyed(&after.tiers, |t| format!("T{}", t.tier))?,
                    &mut changes,
                );
                changes
            }
            "connections" => {
                let after: Vec<ConnectionDoc> = from_json(name, after)?;
                let before: Vec<ConnectionDoc> = from_json(name, &before)?;
                // A key the document's project had and this one lacks: the
                // keys themselves never move, so a person gives them here.
                for a in after.iter().filter(|a| a.keys_from.is_none()) {
                    let had = before.iter().find(|b| b.name == a.name);
                    for n in a.needs.iter().filter(|n| n.set == Some(true)) {
                        let here = had
                            .and_then(|b| b.needs.iter().find(|h| h.secret == n.secret))
                            .and_then(|h| h.set);
                        if here != Some(true) {
                            out.needs.push(Missing {
                                connection: a.name.clone(),
                                secret: n.secret.clone(),
                                set: here,
                            });
                        }
                    }
                }
                connection_changes(&before, &after)?
            }
            "decide_with" => {
                let after: Vec<DecideDoc> = from_json(name, after)?;
                let before: Vec<DecideDoc> = from_json(name, &before)?;
                out.skipped = after
                    .iter()
                    .filter(|a| !before.iter().any(|b| b.tool == a.tool))
                    .map(|a| a.tool.clone())
                    .collect();
                let after: Vec<DecideDoc> = after
                    .into_iter()
                    .filter(|a| !out.skipped.contains(&a.tool))
                    .collect();
                let mut changes = Vec::new();
                merge_diff(
                    "",
                    &keyed(&before, |d| d.tool.clone())?,
                    &keyed(&after, |d| d.tool.clone())?,
                    &mut changes,
                );
                changes
            }
            _ => {
                let after = normalised(name, after)?;
                let mut changes = Vec::new();
                full_diff("", &before, &after, &mut changes);
                changes
            }
        };
        if !changes.is_empty() {
            out.sections.push(SectionChanges {
                name: (*name).to_string(),
                changes,
            });
        }
    }
    Ok(out)
}

/// A replaced section read through its own type, so what it leaves out
/// takes its default as its route would.
fn normalised(name: &str, v: &Value) -> Result<Value, Error> {
    match name {
        "wake" => to_json(&normal::<WakeSettings>(name, v)?),
        "warm" => to_json(&normal::<crate::warm::WarmSettings>(name, v)?),
        "canvas" => to_json(&normal::<crate::canvases::CanvasSettings>(name, v)?),
        "escalation" => to_json(&normal::<EscalationDoc>(name, v)?),
        "memory" => to_json(&normal::<MemoryDoc>(name, v)?),
        "you" => to_json(&normal::<notices::Settings>(name, v)?),
        _ => Ok(v.clone()),
    }
}

fn normal<T: serde::de::DeserializeOwned>(name: &str, v: &Value) -> Result<T, Error> {
    from_json(name, v)
}

fn connection_changes(
    before: &[ConnectionDoc],
    after: &[ConnectionDoc],
) -> Result<Vec<Change>, Error> {
    let mut changes = Vec::new();
    for a in after {
        let at = format!("/{}", pointer_part(&a.name));
        let Some(b) = before.iter().find(|b| b.name == a.name) else {
            let mut added = to_json(a)?;
            if let Some(o) = added.as_object_mut() {
                o.remove("needs");
            }
            changes.push(Change {
                path: at,
                before: Value::Null,
                after: added,
            });
            continue;
        };
        if a.connector != b.connector {
            changes.push(Change {
                path: format!("{at}/connector"),
                before: json!(b.connector),
                after: json!(a.connector),
            });
        }
        if a.keys_from != b.keys_from {
            changes.push(Change {
                path: format!("{at}/keys_from"),
                before: json!(b.keys_from),
                after: json!(a.keys_from),
            });
        }
        merge_diff(
            &format!("{at}/settings"),
            &b.settings,
            &a.settings,
            &mut changes,
        );
        full_diff(
            &format!("{at}/limits"),
            &to_json(&b.limits)?,
            &to_json(&a.limits)?,
            &mut changes,
        );
        if a.application_actions != b.application_actions {
            changes.push(Change {
                path: format!("{at}/application_actions"),
                before: json!(b.application_actions),
                after: json!(a.application_actions),
            });
        }
    }
    Ok(changes)
}

/// A list as an object keyed by each item's name, refusing two of one.
fn keyed<T: Serialize>(
    items: &[T],
    key: impl Fn(&T) -> String,
) -> Result<Map<String, Value>, Error> {
    let mut out = Map::new();
    for item in items {
        let k = key(item);
        if out.insert(k.clone(), to_json(item)?).is_some() {
            return Err(Error::Invalid(format!("the document names {k} twice")));
        }
    }
    Ok(out)
}

/// What `after` adds or changes in `before`; what only `before` has is
/// kept, so it is no change.
fn merge_diff(
    at: &str,
    before: &Map<String, Value>,
    after: &Map<String, Value>,
    out: &mut Vec<Change>,
) {
    for (k, a) in after {
        let path = format!("{at}/{}", pointer_part(k));
        match before.get(k) {
            Some(b) => full_diff(&path, b, a, out),
            None => out.push(Change {
                path,
                before: Value::Null,
                after: a.clone(),
            }),
        }
    }
}

/// Every difference, as a replacing write would make it.
fn full_diff(at: &str, before: &Value, after: &Value, out: &mut Vec<Change>) {
    match (before, after) {
        (Value::Object(b), Value::Object(a)) => {
            for (k, av) in a {
                let path = format!("{at}/{}", pointer_part(k));
                match b.get(k) {
                    Some(bv) => full_diff(&path, bv, av, out),
                    None => out.push(Change {
                        path,
                        before: Value::Null,
                        after: av.clone(),
                    }),
                }
            }
            for (k, bv) in b {
                if !a.contains_key(k) {
                    out.push(Change {
                        path: format!("{at}/{}", pointer_part(k)),
                        before: bv.clone(),
                        after: Value::Null,
                    });
                }
            }
        }
        (b, a) if b != a => out.push(Change {
            path: if at.is_empty() { "/".into() } else { at.into() },
            before: b.clone(),
            after: a.clone(),
        }),
        _ => {}
    }
}

/// One part of a JSON pointer, escaped.
fn pointer_part(s: &str) -> String {
    s.replace('~', "~0").replace('/', "~1")
}

/// The digest a passkey signs for applying `sections` of `document`: the
/// SHA-256 of both, written with their keys in order.
pub fn digest(document: &Value, sections: &[String]) -> String {
    let mut chosen = sections.to_vec();
    chosen.sort();
    chosen.dedup();
    let mut text = String::new();
    canonical(
        &json!({ "document": document, "sections": chosen }),
        &mut text,
    );
    format!("sha256:{}", audit::hex(&Sha256::digest(text.as_bytes())))
}

fn canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(o) => {
            let mut keys: Vec<&String> = o.keys().collect();
            keys.sort();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String((*k).clone()).to_string());
                out.push(':');
                canonical(&o[*k], out);
            }
            out.push('}');
        }
        Value::Array(a) => {
            out.push('[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                canonical(x, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// The sections asked for, each one this server knows and the document
/// holds, in the order they are applied.
pub fn chosen(document: &Value, sections: &[String]) -> Result<Vec<&'static str>, Error> {
    let given = sections_of(document)?;
    if sections.is_empty() {
        return Err(Error::Invalid(
            "choose at least one section to apply".into(),
        ));
    }
    for s in sections {
        if !SECTIONS.contains(&s.as_str()) {
            return Err(Error::Invalid(format!("no section {s}")));
        }
        if !given.contains_key(s) {
            return Err(Error::Invalid(format!("the document has no section {s}")));
        }
    }
    Ok(SECTIONS
        .iter()
        .copied()
        .filter(|s| sections.iter().any(|x| x == s))
        .collect())
}

/// Applies the chosen sections of `document` inside `tx`, as `person`,
/// and records it once as `settings.imported` with the sections, the
/// digest and when it was read, never what it holds.
pub async fn apply(
    tx: &Transaction<'_>,
    person: &Person,
    document: &Value,
    sections: &[String],
) -> Result<Vec<String>, Error> {
    let order = chosen(document, sections)?;
    let given = sections_of(document)?;
    let actor = person.actor();
    let p = person.project_id.as_str();
    for name in &order {
        let v = &given[*name];
        match *name {
            "wake" => {
                wake_settings::set(tx, &actor, p, &from_json(name, v)?).await?;
            }
            "warm" => {
                crate::warm::set_settings(tx, &actor, p, &from_json(name, v)?).await?;
            }
            "canvas" => {
                crate::canvases::set_settings(tx, &actor, p, &from_json(name, v)?).await?;
            }
            "escalation" => {
                let e: EscalationDoc = from_json(name, v)?;
                escalations::set_limits(tx, &actor, p, e.limits).await?;
                escalations::set_policies(tx, &actor, p, &e.policies).await?;
            }
            "policy" => {
                gateway::set_policy(tx, &actor, p, v).await?;
            }
            "memory" => {
                let m: MemoryDoc = from_json(name, v)?;
                memory::set_tokens(tx, &actor, p, m.tokens).await?;
            }
            "models" => apply_models(tx, &actor, p, &from_json(name, v)?).await?,
            "connections" => {
                let list: Vec<ConnectionDoc> = from_json(name, v)?;
                apply_connections(tx, &actor, p, &list).await?
            }
            "decide_with" => {
                let list: Vec<DecideDoc> = from_json(name, v)?;
                apply_decided(tx, person, &list).await?
            }
            "you" => {
                notices::set_settings(tx, person, &from_json(name, v)?).await?;
            }
            _ => unreachable!("chosen keeps to SECTIONS"),
        }
    }
    let applied: Vec<String> = order.iter().map(|s| (*s).to_string()).collect();
    audit::append(
        tx,
        p,
        Entry {
            actor,
            action: "settings.imported".into(),
            target_kind: "project".into(),
            target_id: p.to_string(),
            data: audit::data(&json!({
                "sections": applied,
                "digest": digest(document, sections),
                "exported_at": document["exported_at"],
            })),
        },
    )
    .await?;
    Ok(applied)
}

async fn apply_models(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    doc: &ModelsDoc,
) -> Result<(), Error> {
    let mut have = profiles::list_in(tx, project_id).await?;
    for d in &doc.profiles {
        let p = profiles::Profile {
            name: d.name.clone(),
            kind: d.kind.clone(),
            service_url: d.service_url.clone(),
            key_env: d.key_env.clone(),
            upstream: d.upstream.clone(),
            ..Default::default()
        };
        match have.iter().find(|h| h.name == d.name) {
            Some(h) => {
                profiles::change_in(tx, actor, project_id, &h.id.clone(), p).await?;
            }
            None => have.push(profiles::create_in(tx, actor, project_id, p).await?),
        }
    }
    let now = tiers::list_in(tx, project_id).await?;
    for t in &doc.tiers {
        let profile = have.iter().find(|h| h.name == t.profile).ok_or_else(|| {
            Error::Invalid(format!(
                "T{} runs on a profile named {:?}, which neither the document nor the project has",
                t.tier, t.profile
            ))
        })?;
        let to = tiers::Tier {
            tier: t.tier,
            model: t.model.clone(),
            profile_id: profile.id.clone(),
            harness: t.harness.clone(),
            thinking: t.thinking,
        };
        if now.contains(&to) {
            continue;
        }
        tiers::set_in(tx, actor, project_id, t.tier, Some(to)).await?;
    }
    Ok(())
}

async fn apply_connections(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    doc: &[ConnectionDoc],
) -> Result<(), Error> {
    for d in doc {
        let (k, c) = match connectors::connection(tx, project_id, &d.name).await {
            Ok(found) => found,
            Err(Error::NotFound(_)) => {
                connectors::add_connection(
                    tx,
                    actor,
                    project_id,
                    &d.connector,
                    &d.name,
                    d.keys_from.as_deref(),
                )
                .await?;
                connectors::connection(tx, project_id, &d.name).await?
            }
            Err(e) => return Err(e),
        };
        if k.connector != d.connector {
            return Err(Error::Invalid(format!(
                "the connection {} is {} here, not {}",
                d.name, k.connector, d.connector
            )));
        }
        let mut settings = connectors::settings_of(tx, project_id, &k.name, &c).await?;
        let was = settings.clone();
        settings.extend(d.settings.clone());
        if settings != was {
            connectors::set_settings(tx, actor, project_id, &k.name, &c, &settings).await?;
        }
        let limits = upkeep::limits(tx, project_id, &k.name).await?;
        if (limits.per_run, limits.per_day) != (d.limits.per_run, d.limits.per_day) {
            upkeep::set_limits(
                tx,
                actor,
                project_id,
                &k.name,
                d.limits.per_run,
                d.limits.per_day,
            )
            .await?;
        }
        if connectors::application_actions(tx, project_id, &k.name).await? != d.application_actions
        {
            connectors::set_application_actions(
                tx,
                actor,
                project_id,
                &k.name,
                &c,
                &d.application_actions,
            )
            .await?;
        }
    }
    Ok(())
}

/// Sets how each tool the catalog has is decided. Lowering one to a
/// session is the person's, whose grade must allow deciding it, as by
/// hand; the passkey ceremony that applies the document is what RFC 0011
/// asks for lowering.
async fn apply_decided(
    tx: &Transaction<'_>,
    person: &Person,
    doc: &[DecideDoc],
) -> Result<(), Error> {
    let tools = agents::tools(tx, &person.project_id).await?;
    for d in doc {
        let Some(tool) = tools.iter().find(|t| t.name == d.tool && t.needs_approval) else {
            continue;
        };
        if tool.decide_with == d.with {
            continue;
        }
        if d.with == DecideWith::Session {
            proposals::may_decide(tx, person, &d.tool).await?;
        }
        agents::set_decide_with(tx, &person.actor(), &person.project_id, &d.tool, d.with).await?;
    }
    Ok(())
}

fn to_json<T: Serialize>(v: &T) -> Result<Value, Error> {
    serde_json::to_value(v).map_err(|e| Error::Invalid(format!("settings: {e}")))
}

fn from_json<T: serde::de::DeserializeOwned>(name: &str, v: &Value) -> Result<T, Error> {
    serde_json::from_value(v.clone())
        .map_err(|e| Error::Invalid(format!("the section {name}: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_digest_ignores_key_order_and_section_order() {
        let a = json!({ "b": 1, "a": { "y": [1, 2], "x": "z" } });
        let b = json!({ "a": { "x": "z", "y": [1, 2] }, "b": 1 });
        let s1 = vec!["wake".to_string(), "memory".to_string()];
        let s2 = vec!["memory".to_string(), "wake".to_string()];
        assert_eq!(digest(&a, &s1), digest(&b, &s2));
        assert_ne!(digest(&a, &s1), digest(&a, &s1[..1]));
    }

    #[test]
    fn a_merge_keeps_what_the_document_leaves_out() {
        let before = json!({ "a": 1, "b": 2 });
        let after = json!({ "b": 3, "c/d": 4 });
        let mut out = Vec::new();
        merge_diff(
            "/s",
            before.as_object().unwrap(),
            after.as_object().unwrap(),
            &mut out,
        );
        assert_eq!(
            out,
            vec![
                Change {
                    path: "/s/b".into(),
                    before: json!(2),
                    after: json!(3)
                },
                Change {
                    path: "/s/c~1d".into(),
                    before: Value::Null,
                    after: json!(4)
                },
            ]
        );
        let mut full = Vec::new();
        full_diff("", &before, &after, &mut full);
        assert!(full.contains(&Change {
            path: "/a".into(),
            before: json!(1),
            after: Value::Null
        }));
    }

    #[test]
    fn a_newer_document_is_refused_by_version() {
        let e = sections_of(&json!({ "agentfellows_settings": 2, "sections": {} })).unwrap_err();
        assert!(e.to_string().contains("version 2"), "{e}");
        assert!(sections_of(&json!({ "sections": {} })).is_err());
        assert!(sections_of(&json!({ "agentfellows_settings": 1, "sections": {} })).is_ok());
    }

    #[test]
    fn only_known_sections_the_document_holds_are_chosen() {
        let doc = json!({ "agentfellows_settings": 1, "sections": { "memory": {}, "wake": {} } });
        assert_eq!(
            chosen(&doc, &["memory".into(), "wake".into()]).unwrap(),
            vec!["wake", "memory"]
        );
        assert!(chosen(&doc, &["policy".into()]).is_err());
        assert!(chosen(&doc, &["nothing".into()]).is_err());
        assert!(chosen(&doc, &[]).is_err());
    }
}
