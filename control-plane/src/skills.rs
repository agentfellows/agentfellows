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

/// The `description:` of a SKILL.md's front matter, when it has one.
pub fn description_of(skill_md: &str) -> Option<String> {
    let rest = skill_md.strip_prefix("---")?;
    let (front, _) = rest.split_once("\n---")?;
    front.lines().find_map(|l| {
        let v = l.strip_prefix("description:")?.trim();
        let v = v
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .unwrap_or(v);
        (!v.is_empty()).then(|| v.to_string())
    })
}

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
    /// Where it is kept: in the project's files,
    /// `Skills/brand-voice/SKILL.md`, or in the library (RFC 0052),
    /// `library:brand-voice@3/SKILL.md`.
    pub stored: String,
    /// Where the session puts it under `/skills`: `brand-voice/SKILL.md`.
    pub path: String,
    pub bytes: usize,
    pub sha256: String,
}

/// Where a run's skill came from (RFC 0052): the library's version, or
/// the project's files.
#[derive(Debug, Clone, PartialEq)]
pub enum Home {
    Library(i32),
    Files,
}

/// The files of the skills named, in the order named and by path within
/// each: the library's current version of a skill when it holds one
/// (RFC 0052), read from the project's files otherwise. A skill in
/// neither, or more than a run may be given, is an error saying which.
/// `broker` is `None` where there is no file store; then only library
/// skills can be given.
pub async fn resolve(
    pool: &Pool,
    broker: Option<&broker::Client>,
    project_id: &str,
    names: &[String],
) -> Result<(Vec<SkillFile>, Vec<(String, Home)>), Error> {
    let (library, place, listed) = {
        let conn = pool.get().await?;
        let library = crate::skill_library::current_files(&**conn, project_id, names).await?;
        let from_files: Vec<&String> = names
            .iter()
            .filter(|n| !library.iter().any(|(l, _, _)| l == *n))
            .collect();
        let mut listed = Vec::new();
        let place = if from_files.is_empty() || broker.is_none() {
            None
        } else {
            Some(crate::uploads::place(&**conn, project_id).await?)
        };
        for name in from_files {
            listed.push((name.clone(), files_of(&**conn, project_id, name).await?));
        }
        (library, place, listed)
    };
    let mut out = Vec::new();
    let mut homes = Vec::new();
    let mut total = 0;
    let mut add = |file: SkillFile, out: &mut Vec<SkillFile>| -> Result<(), Error> {
        if out.len() == MAX_FILES {
            return Err(Error::Invalid(format!(
                "a run is given at most {MAX_FILES} skill files"
            )));
        }
        total += file.bytes;
        if total > MAX_TOTAL_BYTES {
            return Err(Error::Invalid(format!(
                "a run's skills are at most {} MB together",
                MAX_TOTAL_BYTES >> 20
            )));
        }
        out.push(file);
        Ok(())
    };
    for name in names {
        if let Some((_, version, files)) = library.iter().find(|(l, _, _)| l == name) {
            for f in files {
                add(
                    SkillFile {
                        stored: crate::skill_library::stored(name, *version, &f.path),
                        path: format!("{name}/{}", f.path),
                        bytes: f.bytes as usize,
                        sha256: f.sha256.clone(),
                    },
                    &mut out,
                )?;
            }
            homes.push((name.clone(), Home::Library(*version)));
            continue;
        }
        let (Some(broker), Some(place)) = (broker, place.as_ref()) else {
            return Err(Error::Invalid(format!(
                "the skill {name} is not in the library, and there is no file store to read it from"
            )));
        };
        let paths = listed
            .iter()
            .find(|(l, _)| l == name)
            .map(|(_, p)| p.clone())
            .unwrap_or_default();
        if !paths
            .iter()
            .any(|p| p == &format!("{FOLDER}/{name}/{SKILL_FILE}"))
        {
            return Err(Error::Invalid(format!(
                "the skill {name} has no {FOLDER}/{name}/{SKILL_FILE}"
            )));
        }
        for stored in paths {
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
            let path = stored[FOLDER.len() + 1..].to_string();
            add(
                SkillFile {
                    sha256: digest(&bytes),
                    bytes: bytes.len(),
                    stored,
                    path,
                },
                &mut out,
            )?;
        }
        homes.push((name.clone(), Home::Files));
    }
    Ok((out, homes))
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
    // `COLLATE "C"` sorts the paths by their bytes, as a file listing does,
    // so the order is the same whatever locale the database was made with.
    let rows = c
        .query(
            "SELECT path FROM agent_runtime.knowledge_files
             WHERE project_id::text = $1 AND starts_with(path, $2)
             ORDER BY path COLLATE \"C\"",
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

/// One of a run's skill files, read again for its session to fetch:
/// from the library's version it was given, or the project's files.
pub async fn bytes(
    pool: &Pool,
    broker: Option<&broker::Client>,
    project_id: &str,
    stored: &str,
) -> Result<Vec<u8>, Error> {
    let conn = pool.get().await?;
    if let Some((name, version, path)) = crate::skill_library::parse_stored(stored) {
        return crate::skill_library::bytes(&**conn, project_id, name, version, path).await;
    }
    let place = crate::uploads::place(&**conn, project_id).await?;
    drop(conn);
    let broker = broker.ok_or_else(|| Error::Invalid("there is no file store".into()))?;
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
    homes: &[(String, Home)],
    files: &[SkillFile],
    untrusted: &[String],
) -> Result<(), Error> {
    let names: Vec<&String> = homes.iter().map(|(n, _)| n).collect();
    let from: Vec<_> = homes
        .iter()
        .map(|(name, home)| match home {
            Home::Library(version) => {
                json!({ "name": name, "from": "library", "version": version })
            }
            Home::Files => json!({ "name": name, "from": "files" }),
        })
        .collect();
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
            data: audit::data(&json!({
                "skills": names,
                "from": from,
                "files": given,
                "untrusted": untrusted,
            })),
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
