//! A project's skill library (RFC 0052): skills an application saves in
//! the server itself, each save a version that never changes. A run is
//! given the library's version of a skill when there is one, and the
//! project's files otherwise ([`crate::skills`]). An application that
//! installs skills as software keeps them in its own folder and saves
//! each here, so there is one copy to keep in step, not two.

use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::skills::{MAX_FILE_BYTES, MAX_FILES, MAX_TOTAL_BYTES, SKILL_FILE, name_ok};

/// At most this many characters of `source`, the application's own note.
pub const MAX_SOURCE: usize = 300;

/// One file of a skill being saved: its path inside the skill and its
/// bytes.
pub struct NewFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// A skill to save.
pub struct Save {
    pub files: Vec<NewFile>,
    pub source: Option<String>,
    /// The version it replaces, 0 for none, when the caller says.
    pub expect_version: Option<i32>,
}

/// One file of a saved version, without its bytes.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FileInfo {
    pub path: String,
    pub bytes: i64,
    pub sha256: String,
}

/// An agent whose current settings name a skill (RFC 0064).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
}

/// A version of a skill, as the API answers it.
#[derive(Debug, Clone, Serialize)]
pub struct Version {
    pub name: String,
    pub version: i32,
    pub files: Vec<FileInfo>,
    pub source: Option<String>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: chrono::DateTime<chrono::Utc>,
    /// Whether this save made no version, being the current one again.
    pub unchanged: bool,
    /// The agents whose current settings name the skill, whatever the
    /// version asked for: settings name a skill, not a version (RFC 0064).
    pub agents: Vec<Agent>,
}

/// A skill the library holds now, as it is listed.
#[derive(Debug, Clone, Serialize)]
pub struct Listed {
    pub name: String,
    pub version: i32,
    pub files: i64,
    pub bytes: i64,
    pub source: Option<String>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: chrono::DateTime<chrono::Utc>,
    /// What it is for, from its SKILL.md's front matter (RFC 0054).
    pub description: Option<String>,
    /// The installed plugin it belongs to, when one holds it (RFC 0054).
    pub plugin: Option<String>,
    /// The agents whose current settings name it (RFC 0064).
    pub agents: Vec<Agent>,
}

/// A text file of a skill, as the API answers it (RFC 0054).
#[derive(Debug, Clone, Serialize)]
pub struct FileText {
    pub path: String,
    pub text: String,
}

/// The problem with a file's path inside a skill, if any: relative, with
/// `/` between parts, none empty, `.`, `..` or hidden.
fn path_problem(path: &str) -> Option<String> {
    let bad = path.is_empty()
        || path.len() > 255
        || path.contains('\\')
        || path
            .split('/')
            .any(|part| part.is_empty() || part.starts_with('.'));
    bad.then(|| {
        format!(
            "{path:?} is not a path inside a skill: relative, parts joined by /, none empty or starting with ."
        )
    })
}

/// The problems with a skill to save, each a sentence.
pub fn problems(name: &str, save: &Save) -> Vec<String> {
    let mut problems = Vec::new();
    if !name_ok(name) {
        problems.push(format!(
            "{name:?} is not a skill's name: a-z, 0-9 and single hyphens, such as brand-voice"
        ));
    }
    if !save.files.iter().any(|f| f.path == SKILL_FILE) {
        problems.push(format!("a skill holds a {SKILL_FILE}"));
    }
    if save.files.len() > MAX_FILES {
        problems.push(format!("a skill holds at most {MAX_FILES} files"));
    }
    let mut total = 0;
    for (i, f) in save.files.iter().enumerate() {
        if let Some(p) = path_problem(&f.path) {
            problems.push(p);
        } else if save.files[..i].iter().any(|g| g.path == f.path) {
            problems.push(format!("{} is given twice", f.path));
        }
        if f.bytes.is_empty() {
            problems.push(format!("{} is empty", f.path));
        }
        if f.bytes.len() > MAX_FILE_BYTES {
            problems.push(format!("{} is over {} MB", f.path, MAX_FILE_BYTES >> 20));
        }
        total += f.bytes.len();
    }
    if total > MAX_TOTAL_BYTES {
        problems.push(format!(
            "a skill's files are at most {} MB together",
            MAX_TOTAL_BYTES >> 20
        ));
    }
    if let Some(s) = &save.source
        && s.chars().count() > MAX_SOURCE
    {
        problems.push(format!("source is at most {MAX_SOURCE} characters"));
    }
    problems
}

/// The latest version of a skill, removed or not: its number and whether
/// it removed the skill. `None` when the library never held it.
async fn latest<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Option<(i32, bool)>, Error> {
    let row = c
        .query_opt(
            "SELECT version, removed FROM agent_runtime.skill_versions
             WHERE project_id::text = $1 AND name = $2
             ORDER BY version DESC LIMIT 1",
            &[&project_id, &name],
        )
        .await?;
    Ok(row.map(|r| (r.get(0), r.get(1))))
}

/// The current version's number, 0 when the library holds no such skill.
async fn current_number<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<i32, Error> {
    Ok(match latest(c, project_id, name).await? {
        Some((v, false)) => v,
        _ => 0,
    })
}

/// Saves a skill's files as a new version, or answers the current one
/// with `unchanged` when the files and source are the same.
pub async fn save(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
    save: Save,
) -> Result<Version, Error> {
    let problems = problems(name, &save);
    if !problems.is_empty() {
        return Err(Error::Invalid(problems.join("; ")));
    }
    // One save of a skill at a time, so two never take the same number.
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('skill ' || $1 || ' ' || $2))",
        &[&project_id, &name],
    )
    .await?;
    let now = current_number(tx, project_id, name).await?;
    if let Some(expected) = save.expect_version
        && expected != now
    {
        return Err(Error::Conflict(format!(
            "the skill {name} is at version {now}, not {expected}"
        )));
    }
    let mut files: Vec<(FileInfo, Vec<u8>)> = save
        .files
        .into_iter()
        .map(|f| {
            let info = FileInfo {
                sha256: digest(&f.bytes),
                bytes: f.bytes.len() as i64,
                path: f.path,
            };
            (info, f.bytes)
        })
        .collect();
    files.sort_by(|a, b| a.0.path.cmp(&b.0.path));
    if now > 0 {
        let current = get(tx, project_id, name, Some(now)).await?;
        let same_files = current.files.len() == files.len()
            && current.files.iter().zip(&files).all(|(a, (b, _))| a == b);
        if same_files && current.source == save.source {
            return Ok(Version {
                unchanged: true,
                ..current
            });
        }
    }
    let version = match latest(tx, project_id, name).await? {
        Some((v, _)) => v + 1,
        None => 1,
    };
    tx.execute(
        "INSERT INTO agent_runtime.skill_versions
             (project_id, name, version, source, created_by_kind, created_by_id)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6)",
        &[
            &project_id,
            &name,
            &version,
            &save.source,
            &actor.kind,
            &actor.id,
        ],
    )
    .await?;
    for (info, bytes) in &files {
        tx.execute(
            "INSERT INTO agent_runtime.skill_version_files
                 (project_id, name, version, path, content, sha256)
             VALUES ($1::text::uuid, $2, $3, $4, $5, $6)",
            &[
                &project_id,
                &name,
                &version,
                &info.path,
                bytes,
                &info.sha256,
            ],
        )
        .await?;
    }
    let infos: Vec<FileInfo> = files.into_iter().map(|(i, _)| i).collect();
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "skill.saved".into(),
            target_kind: "skill".into(),
            target_id: name.into(),
            data: audit::data(&json!({
                "name": name,
                "version": version,
                "source": save.source,
                "files": infos,
            })),
        },
    )
    .await?;
    get(tx, project_id, name, Some(version)).await
}

/// A version of a skill: `version`, or the current one. A removed skill
/// is not found at its current version and is found at earlier ones.
pub async fn get<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
    version: Option<i32>,
) -> Result<Version, Error> {
    let missing = || match version {
        Some(v) => Error::NotFound(format!("version {v} of the skill {name}")),
        None => Error::NotFound(format!("the skill {name}")),
    };
    let version = match version {
        Some(v) => v,
        None => match current_number(c, project_id, name).await? {
            0 => return Err(missing()),
            v => v,
        },
    };
    let row = c
        .query_opt(
            "SELECT source, created_at, removed FROM agent_runtime.skill_versions
             WHERE project_id::text = $1 AND name = $2 AND version = $3",
            &[&project_id, &name, &version],
        )
        .await?
        .ok_or_else(missing)?;
    if row.get::<_, bool>(2) {
        return Err(missing());
    }
    // `COLLATE "C"` sorts the paths by their bytes, as a file listing does,
    // so the order is the same whatever locale the database was made with.
    let files = c
        .query(
            "SELECT path, length(content)::bigint, sha256 FROM agent_runtime.skill_version_files
             WHERE project_id::text = $1 AND name = $2 AND version = $3
             ORDER BY path COLLATE \"C\"",
            &[&project_id, &name, &version],
        )
        .await?
        .iter()
        .map(|r| FileInfo {
            path: r.get(0),
            bytes: r.get(1),
            sha256: r.get(2),
        })
        .collect();
    Ok(Version {
        name: name.into(),
        version,
        files,
        source: row.get(0),
        created_at: row.get(1),
        unchanged: false,
        agents: naming(c, project_id, Some(name))
            .await?
            .into_iter()
            .map(|(_, a)| a)
            .collect(),
    })
}

/// The agents whose current settings name a skill, by agent name, with the
/// skill each names: those naming `skill`, or every skill named when it is
/// `None`. An agent's current settings are its latest revision's.
async fn naming<C: GenericClient>(
    c: &C,
    project_id: &str,
    skill: Option<&str>,
) -> Result<Vec<(String, Agent)>, Error> {
    // `jsonb_array_elements_text` turns the settings' `skills` array into
    // one row per name; `LATERAL` lets the subquery read the member's row.
    let rows = c
        .query(
            "SELECT k.skill, m.id::text, m.name FROM agent_runtime.members m
             JOIN LATERAL (SELECT settings FROM agent_runtime.agent_revisions r
                           WHERE r.member_id = m.id ORDER BY revision DESC LIMIT 1) s ON true
             CROSS JOIN LATERAL jsonb_array_elements_text(
                 CASE WHEN jsonb_typeof(s.settings -> 'skills') = 'array'
                      THEN s.settings -> 'skills' ELSE '[]'::jsonb END) AS k(skill)
             WHERE m.project_id::text = $1 AND m.kind = 'agent'
               AND ($2::text IS NULL OR k.skill = $2)
             ORDER BY m.name, m.id",
            &[&project_id, &skill],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            (
                r.get(0),
                Agent {
                    id: r.get(1),
                    name: r.get(2),
                },
            )
        })
        .collect())
}

/// The skills the library holds now, by name.
pub async fn list<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Listed>, Error> {
    let rows = c
        .query(
            "SELECT v.name, v.version, v.source, v.created_at,
                    count(f.path), coalesce(sum(length(f.content)), 0)::bigint,
                    (SELECT m.content FROM agent_runtime.skill_version_files m
                     WHERE m.project_id::text = $1 AND m.name = v.name
                       AND m.version = v.version AND m.path = 'SKILL.md'),
                    (SELECT p.name FROM agent_runtime.plugins p
                     WHERE p.project_id::text = $1 AND v.name = ANY (p.skills)
                     ORDER BY p.name LIMIT 1)
             FROM (SELECT DISTINCT ON (name) name, version, removed, source, created_at
                   FROM agent_runtime.skill_versions WHERE project_id::text = $1
                   ORDER BY name, version DESC) v
             LEFT JOIN agent_runtime.skill_version_files f
                 ON f.project_id::text = $1 AND f.name = v.name AND f.version = v.version
             WHERE NOT v.removed
             GROUP BY v.name, v.version, v.source, v.created_at
             ORDER BY v.name",
            &[&project_id],
        )
        .await?;
    let named = naming(c, project_id, None).await?;
    Ok(rows
        .iter()
        .map(|r| Listed {
            name: r.get(0),
            version: r.get(1),
            source: r.get(2),
            updated_at: r.get(3),
            files: r.get(4),
            bytes: r.get(5),
            description: r
                .get::<_, Option<Vec<u8>>>(6)
                .and_then(|b| crate::skills::description_of(&String::from_utf8_lossy(&b))),
            plugin: r.get(7),
            agents: named
                .iter()
                .filter(|(skill, _)| *skill == r.get::<_, String>(0))
                .map(|(_, a)| a.clone())
                .collect(),
        })
        .collect())
}

/// One file of a skill as text: of `version`, or the current one
/// (RFC 0054). Not found when the skill, the version or the file is
/// missing; refused when the file is not UTF-8 text.
pub async fn file_text<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
    path: &str,
    version: Option<i32>,
) -> Result<FileText, Error> {
    let v = get(c, project_id, name, version).await?;
    let bytes = bytes(c, project_id, name, v.version, path).await?;
    let text = String::from_utf8(bytes)
        .map_err(|_| Error::Invalid(format!("{path} of the skill {name} is not text")))?;
    Ok(FileText {
        path: path.into(),
        text,
    })
}

/// Removes a skill from the library, as a version with no files. Refused
/// while an agent's current settings name it, so none is left falling
/// back to the project's files without anyone deciding so.
pub async fn remove(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    name: &str,
) -> Result<(), Error> {
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('skill ' || $1 || ' ' || $2))",
        &[&project_id, &name],
    )
    .await?;
    let now = current_number(tx, project_id, name).await?;
    if now == 0 {
        return Err(Error::NotFound(format!("the skill {name}")));
    }
    let agents: Vec<String> = naming(tx, project_id, Some(name))
        .await?
        .into_iter()
        .map(|(_, a)| a.name)
        .collect();
    if !agents.is_empty() {
        return Err(Error::Conflict(format!(
            "the skill {name} is named by {}: change their skills first",
            agents.join(", ")
        )));
    }
    let version = now + 1;
    tx.execute(
        "INSERT INTO agent_runtime.skill_versions
             (project_id, name, version, removed, created_by_kind, created_by_id)
         VALUES ($1::text::uuid, $2, $3, true, $4, $5)",
        &[&project_id, &name, &version, &actor.kind, &actor.id],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "skill.removed".into(),
            target_kind: "skill".into(),
            target_id: name.into(),
            data: audit::data(&json!({ "name": name, "version": version })),
        },
    )
    .await?;
    Ok(())
}

/// The current version of each named skill the library holds, by name:
/// the version and its files, in path order. Skills it does not hold are
/// left out, for the project's files to give.
pub async fn current_files<C: GenericClient>(
    c: &C,
    project_id: &str,
    names: &[String],
) -> Result<Vec<(String, i32, Vec<FileInfo>)>, Error> {
    let mut out = Vec::new();
    for name in names {
        let v = current_number(c, project_id, name).await?;
        if v > 0 {
            let version = get(c, project_id, name, Some(v)).await?;
            out.push((name.clone(), v, version.files));
        }
    }
    Ok(out)
}

/// Where a run keeps a library file it was given, in place of a path in
/// the project's files: `library:<name>@<version>/<path>`. No path in the
/// files starts so, since they start with `Skills/`.
pub fn stored(name: &str, version: i32, path: &str) -> String {
    format!("library:{name}@{version}/{path}")
}

/// The name, version and path of a library file a run keeps, or `None`
/// for a path in the project's files.
pub fn parse_stored(stored: &str) -> Option<(&str, i32, &str)> {
    let rest = stored.strip_prefix("library:")?;
    let (name_version, path) = rest.split_once('/')?;
    let (name, version) = name_version.split_once('@')?;
    Some((name, version.parse().ok()?, path))
}

/// The bytes of one file of one version.
pub async fn bytes<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
    version: i32,
    path: &str,
) -> Result<Vec<u8>, Error> {
    c.query_opt(
        "SELECT content FROM agent_runtime.skill_version_files
         WHERE project_id::text = $1 AND name = $2 AND version = $3 AND path = $4",
        &[&project_id, &name, &version, &path],
    )
    .await?
    .map(|r| r.get(0))
    .ok_or_else(|| Error::NotFound(format!("{path} of version {version} of the skill {name}")))
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, text: &str) -> NewFile {
        NewFile {
            path: path.into(),
            bytes: text.as_bytes().to_vec(),
        }
    }

    #[test]
    fn a_skill_to_save_is_checked() {
        let good = Save {
            files: vec![file("SKILL.md", "x"), file("examples/one.md", "y")],
            source: Some("catalog:source-check@1.2.0".into()),
            expect_version: None,
        };
        assert!(problems("source-check", &good).is_empty());
        let bad = Save {
            files: vec![
                file("notes.md", "x"),
                file("../up.md", "x"),
                file(".hidden", "x"),
                file("a//b", "x"),
                file("notes.md", "x"),
                file("empty.md", ""),
            ],
            source: Some("s".repeat(MAX_SOURCE + 1)),
            expect_version: None,
        };
        let found = problems("Bad Name", &bad).join("\n");
        for expected in [
            "not a skill's name",
            "holds a SKILL.md",
            "\"../up.md\" is not a path",
            "\".hidden\" is not a path",
            "\"a//b\" is not a path",
            "notes.md is given twice",
            "empty.md is empty",
            "source is at most",
        ] {
            assert!(found.contains(expected), "{expected} in {found}");
        }
    }

    #[test]
    fn a_library_file_is_told_from_a_files_path() {
        let s = stored("source-check", 3, "examples/one.md");
        assert_eq!(s, "library:source-check@3/examples/one.md");
        assert_eq!(
            parse_stored(&s),
            Some(("source-check", 3, "examples/one.md"))
        );
        assert_eq!(parse_stored("Skills/source-check/SKILL.md"), None);
    }
}
