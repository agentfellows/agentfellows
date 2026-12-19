//! `fella skills`: the project's skill library through the server's `/v1`
//! (control-plane RFC 0064, section 2). A skill is a folder holding a
//! `SKILL.md`; every save is a version that never changes.

use std::path::Path;

use agentfellows_client::{Error, LibrarySkill, NewSkill, NewSkillFile};

use crate::args::Args;
use crate::ask;
use crate::server::{self, Server};

pub const HELP: &str = "fella skills: the project's skill library

usage:
  fella skills list
  fella skills show NAME [--version N]
  fella skills add FOLDER [--name NAME] [--expect-version N]
                                a new version when NAME exists
  fella skills remove NAME [--yes]
  fella skills move NAME [--yes]
                                from the project's files (Skills/NAME/) to the library

options:
  --json              print the server's answer as JSON
  -c, --config FILE   the system's fella.toml (default: ./fella.toml, or FELLA_CONFIG)

The server's address and key come from the system's app.env, or from
FELLA_URL and FELLA_KEY.
";

/// The limits on a skill, the server's (control-plane RFC 0052), checked
/// here too so a folder that breaks them is not sent.
const MAX_FILES: usize = 100;
const MAX_FILE_BYTES: usize = 1 << 20;
const MAX_TOTAL_BYTES: usize = 5 << 20;
const SKILL_FILE: &str = "SKILL.md";

pub fn run(args: &[String]) -> Result<(), String> {
    let a = Args::read(
        args,
        &["--name", "--version", "--expect-version"],
        &["--json", "--yes"],
    )?;
    let Some((command, rest)) = a.words.split_first() else {
        print!("{HELP}");
        return Ok(());
    };
    if command == "help" {
        print!("{HELP}");
        return Ok(());
    }
    let server = server::find(&a.config())?;
    let one = |what: &str| -> Result<&str, String> {
        match rest {
            [name] => Ok(name.as_str()),
            _ => Err(format!("usage: fella skills {command} {what}")),
        }
    };
    let json = a.has("--json");
    match command.as_str() {
        "list" => list(&server, json),
        "show" => {
            let version = number(&a, "--version")?;
            show(&server, one("NAME")?, version, json)
        }
        "add" => {
            let expect = number(&a, "--expect-version")?;
            add(
                &server,
                Path::new(one("FOLDER")?),
                a.value("--name"),
                expect,
                json,
            )
        }
        "remove" => remove(&server, one("NAME")?, a.has("--yes"), json),
        "move" => move_to_library(&server, one("NAME")?, a.has("--yes"), json),
        other => Err(format!(
            "unknown command skills {other}; see fella skills help"
        )),
    }
}

/// The option `name` as a number, if it was given.
fn number(a: &Args, name: &str) -> Result<Option<i32>, String> {
    a.value(name)
        .map(|v| v.parse().map_err(|_| format!("{name} needs a number")))
        .transpose()
}

fn list(server: &Server, json: bool) -> Result<(), String> {
    let skills = server::block_on(server.client.skills())?.map_err(|e| server.explain(e))?;
    if json {
        return server::print_json(&skills);
    }
    if skills.is_empty() {
        println!("The library holds no skills. Add one with fella skills add FOLDER.");
        return Ok(());
    }
    let mut rows = vec![vec![
        "NAME".to_string(),
        "VERSION".to_string(),
        "FILES".to_string(),
        "FROM".to_string(),
        "AGENTS".to_string(),
    ]];
    for s in &skills {
        rows.push(vec![
            s.name.clone(),
            s.version.to_string(),
            s.files.to_string(),
            from(s),
            ask::names(&s.agents.iter().map(|a| a.name.clone()).collect::<Vec<_>>()),
        ]);
    }
    print!("{}", ask::table(&rows));
    Ok(())
}

/// Where a listed skill came from: its plugin, or the source its saver
/// noted.
fn from(s: &LibrarySkill) -> String {
    match (&s.plugin, &s.source) {
        (Some(p), _) => format!("plugin {p}"),
        (None, Some(source)) => source.clone(),
        (None, None) => "-".to_string(),
    }
}

fn show(server: &Server, name: &str, version: Option<i32>, json: bool) -> Result<(), String> {
    let skill = server::block_on(server.client.skill(name, version))?
        .map_err(|e| not_found(server, e, name))?;
    if json {
        return server::print_json(&skill);
    }
    println!("{}, version {}", skill.name, skill.version);
    println!(
        "  saved   {}",
        skill.created_at.format("%Y-%m-%d %H:%M UTC")
    );
    println!("  from    {}", skill.source.as_deref().unwrap_or("-"));
    let agents: Vec<String> = skill.agents.iter().map(|a| a.name.clone()).collect();
    println!("  agents  {}", ask::names(&agents));
    println!("  files");
    for f in &skill.files {
        println!("    {}  {}", f.path, ask::size(f.bytes));
    }
    let text = server::block_on(
        server
            .client
            .skill_file(name, SKILL_FILE, Some(skill.version)),
    )?
    .map_err(|e| server.explain(e))?;
    println!("\n--- {SKILL_FILE}\n{}", text.text.trim_end());
    Ok(())
}

/// A skill that is not in the library, said with what to do.
fn not_found(server: &Server, e: Error, name: &str) -> String {
    if e.code() == Some("not_found") {
        return format!("the library holds no skill {name}; see fella skills list");
    }
    server.explain(e)
}

fn add(
    server: &Server,
    folder: &Path,
    name: Option<&str>,
    expect: Option<i32>,
    json: bool,
) -> Result<(), String> {
    let name = match name {
        Some(n) => n.to_string(),
        None => folder
            .canonicalize()
            .map_err(|e| format!("{}: {e}", folder.display()))?
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(format!("{}: name the skill with --name", folder.display()))?
            .to_string(),
    };
    let (files, skipped) = read_folder(folder)?;
    for s in &skipped {
        eprintln!("left out {s}: hidden files and links are not part of a skill");
    }
    let problems = problems(&name, &files);
    if !problems.is_empty() {
        return Err(format!(
            "{} is not a skill to save: {}",
            folder.display(),
            problems.join("; ")
        ));
    }
    // The version this save replaces, so a save over a version someone
    // else made since is refused rather than lost.
    let expect = match expect {
        Some(v) => v,
        None => match server::block_on(server.client.skill(&name, None))? {
            Ok(current) => current.version,
            Err(e) if e.code() == Some("not_found") => 0,
            Err(e) => return Err(server.explain(e)),
        },
    };
    // The folder's name alone: where it lies on this machine is nobody
    // else's business.
    let source = folder.canonicalize().ok().and_then(|p| {
        p.file_name()
            .map(|n| format!("folder:{}", n.to_string_lossy()))
    });
    let save = NewSkill {
        files: files.into_iter().map(to_send).collect(),
        source,
        expect_version: Some(expect),
    };
    let saved = server::block_on(server.client.save_skill(&name, &save))?
        .map_err(|e| refused_save(server, e, &name, expect))?;
    if json {
        return server::print_json(&saved);
    }
    if saved.unchanged {
        println!("{name}: unchanged, still version {}", saved.version);
    } else {
        println!(
            "{name}: saved as version {} ({} files)",
            saved.version,
            saved.files.len()
        );
    }
    Ok(())
}

/// A refused save, said with what to do.
fn refused_save(server: &Server, e: Error, name: &str, expect: i32) -> String {
    match e.code() {
        Some("plugin_owned") => format!(
            "{e}. A plugin's skill changes with its plugin: fella plugins update, or fella plugins remove"
        ),
        Some("conflict") if expect == 0 => format!(
            "the library holds {name} already ({e}); to save over it, give --expect-version with its version, from fella skills show {name}"
        ),
        Some("conflict") => format!(
            "{e}: someone saved a newer version. Read it with fella skills show {name}, then save again"
        ),
        _ => server.explain(e),
    }
}

/// A skill's file: its path inside the skill, with `/` between processes,
/// and its bytes.
type SkillFile = (String, Vec<u8>);

/// The plain files under `folder`, by path inside it, in order; and the
/// hidden files and links left out.
fn read_folder(folder: &Path) -> Result<(Vec<SkillFile>, Vec<String>), String> {
    let mut files = Vec::new();
    let mut skipped = Vec::new();
    walk(folder, "", &mut files, &mut skipped)?;
    files.sort();
    Ok((files, skipped))
}

fn walk(
    dir: &Path,
    prefix: &str,
    files: &mut Vec<SkillFile>,
    skipped: &mut Vec<String>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name().to_string_lossy().to_string();
        let path = format!("{prefix}{name}");
        // `file_type` does not follow a link, so a link is seen as one.
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if name.starts_with('.') || kind.is_symlink() {
            skipped.push(path);
        } else if kind.is_dir() {
            walk(&entry.path(), &format!("{path}/"), files, skipped)?;
        } else if kind.is_file() {
            let bytes = std::fs::read(entry.path()).map_err(|e| format!("{path}: {e}"))?;
            files.push((path, bytes));
        }
    }
    Ok(())
}

/// What is wrong with saving `files` as the skill `name`, each a sentence.
fn problems(name: &str, files: &[SkillFile]) -> Vec<String> {
    let mut out = Vec::new();
    if !name_ok(name) {
        out.push(format!(
            "{name:?} is not a skill's name: a-z, 0-9 and single hyphens, such as brand-voice; name it with --name"
        ));
    }
    if !files.iter().any(|(p, _)| p == SKILL_FILE) {
        out.push(format!("it has no {SKILL_FILE}"));
    }
    if files.len() > MAX_FILES {
        out.push(format!(
            "a skill holds at most {MAX_FILES} files, not {}",
            files.len()
        ));
    }
    for (path, bytes) in files {
        if bytes.is_empty() {
            out.push(format!("{path} is empty"));
        }
        if bytes.len() > MAX_FILE_BYTES {
            out.push(format!("{path} is over 1 MB"));
        }
    }
    let total: usize = files.iter().map(|(_, b)| b.len()).sum();
    if total > MAX_TOTAL_BYTES {
        out.push("a skill's files come to at most 5 MB".to_string());
    }
    out
}

/// Whether `name` is a skill's name: a-z, 0-9 and single hyphens, at most
/// 64 characters, as the server checks it.
fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.split('-').all(|process| {
            !process.is_empty()
                && process
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// A file as the server takes it: words as text, anything else in base64.
fn to_send((path, bytes): SkillFile) -> NewSkillFile {
    match String::from_utf8(bytes) {
        Ok(text) => NewSkillFile::text(path, text),
        // `into_bytes` gives back the bytes that were not UTF-8.
        Err(not_text) => NewSkillFile {
            path,
            text: None,
            base64: Some(base64(&not_text.into_bytes())),
        },
    }
}

/// Standard base64 with padding, as the server reads it. Written here, a
/// few lines, rather than adding a library for it.
fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        // Three bytes make 24 bits, read as four letters of 6 bits each.
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn remove(server: &Server, name: &str, yes: bool, json: bool) -> Result<(), String> {
    let skill = server::block_on(server.client.skill(name, None))?
        .map_err(|e| not_found(server, e, name))?;
    if !skill.agents.is_empty() {
        let agents: Vec<String> = skill.agents.iter().map(|a| a.name.clone()).collect();
        return Err(format!(
            "{name} is named in the settings of {}: take it out of their skills first, on the console's agent pages",
            agents.join(", ")
        ));
    }
    if !yes {
        if !ask::can_ask() {
            return Err(format!(
                "not removed: no one to ask; add --yes to remove {name}"
            ));
        }
        let question = format!(
            "Remove {name} (version {}, {} files) from the library, every version of it?",
            skill.version,
            skill.files.len()
        );
        if !ask::yes(&question)? {
            println!("Nothing removed.");
            return Ok(());
        }
    }
    server::block_on(server.client.remove_skill(name))?.map_err(|e| match e.code() {
        Some("plugin_owned") => format!("{e}; with fella plugins remove"),
        Some("conflict") => format!("{e}; take it out of those agents' skills first"),
        _ => server.explain(e),
    })?;
    if json {
        return server::print_json(&serde_json::json!({ "removed": name }));
    }
    println!("{name}: removed from the library");
    Ok(())
}

/// Saves the skill under `Skills/NAME/` in the project's files to the
/// library, with the source `files:Skills/NAME`. The files stay where
/// they are; from the next run, agents that name it are given the
/// library's version.
fn move_to_library(server: &Server, name: &str, yes: bool, json: bool) -> Result<(), String> {
    let folder = format!("Skills/{name}");
    let paths = server::block_on(files_under(server, &folder))??;
    if paths.is_empty() {
        return Err(format!("the project's files have nothing under {folder}/"));
    }
    let mut files = Vec::new();
    for path in &paths {
        let text = server::block_on(server.client.file_text(path))?.map_err(|e| {
            if e.code() == Some("invalid") {
                format!(
                    "{path} is not text, and only text files are read from the project's files; save the folder with fella skills add instead ({e})"
                )
            } else {
                server.explain(e)
            }
        })?;
        let inside = path.strip_prefix(&format!("{folder}/")).unwrap_or(path);
        files.push((inside.to_string(), text.into_bytes()));
    }
    let problems = problems(name, &files);
    if !problems.is_empty() {
        return Err(format!(
            "{folder}/ is not a skill to save: {}",
            problems.join("; ")
        ));
    }
    if !yes {
        if !ask::can_ask() {
            return Err(format!(
                "not moved: no one to ask; add --yes to move {name}"
            ));
        }
        println!("{folder}/ holds {} files:", files.len());
        for (path, bytes) in &files {
            println!("  {path}  {}", ask::size(bytes.len() as u64));
        }
        let question = format!(
            "Save them to the library as {name}? Agents that name it are given the library's version from their next run; the files stay where they are."
        );
        if !ask::yes(&question)? {
            println!("Nothing moved.");
            return Ok(());
        }
    }
    let save = NewSkill {
        files: files.into_iter().map(to_send).collect(),
        source: Some(format!("files:{folder}")),
        // A skill the library holds already is not replaced by this one.
        expect_version: Some(0),
    };
    let saved = server::block_on(server.client.save_skill(name, &save))?
        .map_err(|e| refused_save(server, e, name, 0))?;
    if json {
        return server::print_json(&saved);
    }
    println!(
        "{name}: in the library as version {}; {folder}/ is left as it was",
        saved.version
    );
    Ok(())
}

/// Every file's path under `folder` of the project's files, in order.
async fn files_under(server: &Server, folder: &str) -> Result<Vec<String>, String> {
    let mut found = Vec::new();
    let mut folders = vec![folder.to_string()];
    while let Some(f) = folders.pop() {
        let listing = server.client.files(&f).await.map_err(|e| {
            if e.code() == Some("not_found") {
                format!("the project's files have no folder {f}")
            } else {
                server.explain(e)
            }
        })?;
        found.extend(listing.files.into_iter().map(|e| e.path));
        folders.extend(listing.folders.into_iter().map(|d| d.path));
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(&[0xff, 0xfe, 0x00, 0x01]), "//4AAQ==");
    }

    #[test]
    fn names_follow_the_open_format() {
        assert!(name_ok("brand-voice"));
        assert!(name_ok("v2"));
        assert!(!name_ok("Brand"));
        assert!(!name_ok("a--b"));
        assert!(!name_ok("-a"));
        assert!(!name_ok(&"a".repeat(65)));
    }

    #[test]
    fn a_folder_is_read_without_hidden_files() {
        let dir = std::env::temp_dir().join(format!("fella-skill-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::write(dir.join("SKILL.md"), "---\nname: x\n---\nHi.\n").unwrap();
        std::fs::write(dir.join("scripts/run.sh"), "echo hi\n").unwrap();
        std::fs::write(dir.join(".DS_Store"), [0u8, 1]).unwrap();
        let (files, skipped) = read_folder(&dir).unwrap();
        let paths: Vec<&str> = files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths, ["SKILL.md", "scripts/run.sh"]);
        assert_eq!(skipped, [".DS_Store"]);
        assert!(problems("x", &files).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn problems_name_what_is_wrong() {
        let files = vec![("notes.md".to_string(), Vec::new())];
        let found = problems("Bad Name", &files).join("\n");
        assert!(found.contains("not a skill's name"), "{found}");
        assert!(found.contains("no SKILL.md"), "{found}");
        assert!(found.contains("notes.md is empty"), "{found}");
    }

    #[test]
    fn text_goes_as_text_and_bytes_as_base64() {
        let t = to_send(("a.md".into(), b"hi".to_vec()));
        assert_eq!((t.text.as_deref(), t.base64), (Some("hi"), None));
        let b = to_send(("a.png".into(), vec![0xff, 0xfe]));
        assert_eq!((b.text, b.base64.as_deref()), (None, Some("//4=")));
    }
}
