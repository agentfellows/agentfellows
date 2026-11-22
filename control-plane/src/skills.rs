//! An agent's skills (RFC 0040): know-how in the open skill format, kept
//! in the project's files under `Skills/<name>/`, each folder with a
//! `SKILL.md`. An agent's settings name the skills it may load; when its
//! run starts, each skill's files are read, their sizes and digests given
//! to its session, and agent-workspace fetches them before the sandbox
//! starts and mounts them read-only (its RFC 0023). The harness sees each
//! skill's name and one line, and reads the rest only when the task needs
//! it, so a skill costs little until it is used.

use deadpool_postgres::Pool;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::broker::{self, FileGet};

/// The folder of the project's files that holds its skills.
pub const FOLDER: &str = "Skills";

/// The file every skill holds at its top.
pub const SKILL_FILE: &str = "SKILL.md";

/// At most this many skills an agent names.
pub const MAX_SKILLS: usize = 20;

/// Limits on a run's skills, agent-workspace's own (its RFC 0023), so a
/// run that would break them ends before its session is asked for.
pub const MAX_FILES: usize = 100;
pub const MAX_FILE_BYTES: usize = 1 << 20;
pub const MAX_TOTAL_BYTES: usize = 5 << 20;

/// Whether `name` is a skill's name by the open format's rule: a-z, 0-9
/// and single hyphens, at most 64 characters.
pub fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// The problems with the skills an agent's settings name, each a sentence.
pub fn problems(names: &[String]) -> Vec<String> {
    let mut problems = Vec::new();
    if names.len() > MAX_SKILLS {
        problems.push(format!("an agent names at most {MAX_SKILLS} skills"));
    }
    for (i, n) in names.iter().enumerate() {
        if !name_ok(n) {
            problems.push(format!(
                "{n:?} is not a skill's name: a-z, 0-9 and single hyphens, such as brand-voice"
            ));
        } else if names[..i].contains(n) {
            problems.push(format!("the skill {n} is named twice"));
        }
    }
    problems
}

/// One file of one skill, as its run is given it.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillFile {
    /// Where it is in the project's files: `Skills/brand-voice/SKILL.md`.
    pub stored: String,
    /// Where the session puts it under `/skills`: `brand-voice/SKILL.md`.
    pub path: String,
    pub bytes: usize,
    pub sha256: String,
}

/// The files of the skills named, read from the project's files in the
/// order named and by path within each. A skill with no `SKILL.md`, or
/// more than a run may be given, is an error saying which.
pub async fn resolve(
    pool: &Pool,
    broker: &broker::Client,
    project_id: &str,
    names: &[String],
) -> Result<Vec<SkillFile>, Error> {
    let (place, listed) = {
        let conn = pool.get().await?;
        let place = crate::uploads::place(&**conn, project_id).await?;
        let mut listed = Vec::new();
        for name in names {
            listed.push((name, files_of(&**conn, project_id, name).await?));
        }
        (place, listed)
    };
    let mut out = Vec::new();
    let mut total = 0;
    for (name, paths) in listed {
        if !paths
            .iter()
            .any(|p| p == &format!("{FOLDER}/{name}/{SKILL_FILE}"))
        {
            return Err(Error::Invalid(format!(
                "the skill {name} has no {FOLDER}/{name}/{SKILL_FILE}"
            )));
        }
        for stored in paths {
            if out.len() == MAX_FILES {
                return Err(Error::Invalid(format!(
                    "a run is given at most {MAX_FILES} skill files"
                )));
            }
            let bytes = broker
                .file_get(&FileGet {
                    project_id: project_id.into(),
                    place: place.clone(),
                    path: stored.clone(),
                    max: MAX_FILE_BYTES,
                })
                .await
                .map_err(|why| Error::Invalid(format!("{stored} cannot be read: {why}")))?;
            if bytes.is_empty() {
                // agent-workspace takes no empty file; an empty one says
                // nothing, so it is left out.
                continue;
            }
            total += bytes.len();
            if total > MAX_TOTAL_BYTES {
                return Err(Error::Invalid(format!(
                    "a run's skills are at most {} MB together",
                    MAX_TOTAL_BYTES >> 20
                )));
            }
            let path = stored[FOLDER.len() + 1..].to_string();
            out.push(SkillFile {
                sha256: digest(&bytes),
                bytes: bytes.len(),
                stored,
                path,
            });
        }
    }
    Ok(out)
}

/// The files of one skill the project's files hold, by path, leaving out
/// hidden files and folders such as `.versions/`, which keep what a file
/// said before.
async fn files_of<C: GenericClient>(
    c: &C,
    project_id: &str,
    name: &str,
) -> Result<Vec<String>, Error> {
    let prefix = format!("{FOLDER}/{name}/");
    let rows = c
        .query(
            "SELECT path FROM agent_runtime.knowledge_files
             WHERE project_id::text = $1 AND starts_with(path, $2)
             ORDER BY path",
            &[&project_id, &prefix],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| r.get::<_, String>(0))
        .filter(|p| {
            p[prefix.len()..]
                .split('/')
                .all(|part| !part.starts_with('.'))
        })
        .collect())
}

/// One of a run's skill files, read again for its session to fetch.
pub async fn bytes(
    pool: &Pool,
    broker: &broker::Client,
    project_id: &str,
    stored: &str,
) -> Result<Vec<u8>, Error> {
    let place = {
        let conn = pool.get().await?;
        crate::uploads::place(&**conn, project_id).await?
    };
    broker
        .file_get(&FileGet {
            project_id: project_id.into(),
            place,
            path: stored.into(),
            max: MAX_FILE_BYTES,
        })
        .await
        .map_err(|why| Error::Invalid(format!("{stored} cannot be read: {why}")))
}

/// The files in the session's manifest, each fetched from
/// `<server>/v1/runs/<id>/skills/<n>`.
pub fn manifest_files(files: &[SkillFile], url: impl Fn(usize) -> String) -> Vec<Value> {
    files
        .iter()
        .enumerate()
        .map(
            |(n, f)| json!({ "path": f.path, "url": url(n), "bytes": f.bytes, "sha256": f.sha256 }),
        )
        .collect()
}

/// Records which skills a run was given: `run.skills_given`, each file's
/// path, size and digest, never what it says.
pub async fn record(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    run_id: &str,
    names: &[String],
    files: &[SkillFile],
) -> Result<(), Error> {
    let given: Vec<_> = files
        .iter()
        .map(|f| json!({ "path": f.path, "bytes": f.bytes, "sha256": f.sha256 }))
        .collect();
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "run.skills_given".into(),
            target_kind: "run".into(),
            target_id: run_id.into(),
            data: audit::data(&json!({ "skills": names, "files": given })),
        },
    )
    .await?;
    Ok(())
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

    #[test]
    fn names_follow_the_open_format() {
        for good in ["brand-voice", "a", "signal-curation-2"] {
            assert!(name_ok(good), "{good}");
        }
        for bad in [
            "",
            "Brand",
            "brand--voice",
            "-x",
            "x-",
            "a b",
            "../x",
            &"x".repeat(65),
        ] {
            assert!(!name_ok(bad), "{bad}");
        }
    }

    #[test]
    fn an_agents_skills_are_checked() {
        assert!(problems(&["brand-voice".into()]).is_empty());
        let twice = problems(&["a".into(), "a".into()]);
        assert_eq!(twice, ["the skill a is named twice"]);
        assert_eq!(problems(&["Bad".into()]).len(), 1);
        let many: Vec<String> = (0..=MAX_SKILLS).map(|i| format!("s{i}")).collect();
        assert_eq!(problems(&many).len(), 1);
    }
}
