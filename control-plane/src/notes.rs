//! An agent's notes as Markdown files (RFC 0034 step 2): what it keeps
//! between runs lives in `Memory/` inside its own folder of the project's
//! files, where a person reads and edits it. Every run is given an index,
//! a line a file; the agent opens a note with `knowledge_read` when it
//! needs it and keeps one with `note_save`. The files are the original:
//! the knowledge index and the audit chain are made from them.
//!
//! A project without a knowledge store keeps its agents' notes as memory
//! records, as before.

use std::collections::{BTreeMap, HashSet};

use agent_lore::{Filter, Kind, Lore, PgStore, Trust};
use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio_postgres::GenericClient;

use crate::Error;
use crate::broker;
use crate::files;
use crate::knowledge::{self, Writer};
use crate::runs::Run;

/// The folder of notes inside an agent's own folder.
pub const FOLDER: &str = "Memory";

/// The most notes the index lists, newest first; the rest are counted.
pub const MAX_LISTED: usize = 60;

/// The most notes a run saves.
pub const MAX_SAVES: i64 = 5;

/// A tool's answer: the result, or why not for the agent to read.
type ToolAnswer = Result<Result<Value, String>, Error>;

/// Whether the project keeps its files in a knowledge store, which notes
/// as files need.
pub async fn has_store<C: GenericClient>(c: &C, project_id: &str) -> Result<bool, Error> {
    Ok(c.query_opt(
        "SELECT 1 FROM agent_runtime.knowledge WHERE project_id::text = $1",
        &[&project_id],
    )
    .await?
    .is_some())
}

/// The agent's folder of notes, such as `Agents/Bella/Memory`; `None`
/// when the project has no knowledge store, so its notes stay records.
pub async fn folder<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: &str,
) -> Result<Option<String>, Error> {
    if !has_store(c, project_id).await? {
        return Ok(None);
    }
    let own = files::own_folder(c, project_id, agent_id).await?;
    Ok(Some(format!("{own}/{FOLDER}")))
}

/// The index of the agent's notes for its prompt: a line a file, its
/// path, its title and the day it last changed, newest first. Empty when
/// it has none.
pub async fn index<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: &str,
) -> Result<String, Error> {
    let Some(folder) = folder(c, project_id, agent_id).await? else {
        return Ok(String::new());
    };
    let rows = c
        .query(
            "SELECT f.path, f.modified,
                    (SELECT p.heading FROM agent_runtime.knowledge_passages p
                     WHERE p.project_id = f.project_id AND p.path = f.path AND p.heading <> ''
                     ORDER BY p.id LIMIT 1)
             FROM agent_runtime.knowledge_files f
             WHERE f.project_id::text = $1 AND f.path LIKE $2
             ORDER BY f.modified DESC, f.path",
            &[&project_id, &format!("{}/%", like_escaped(&folder))],
        )
        .await?;
    let notes: Vec<(String, i64, Option<String>)> = rows
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .filter(|(path, _, _): &(String, i64, Option<String>)| is_note(path))
        .collect();
    // Notes a person shared with this agent one by one (RFC 0034): it reads
    // them as part of its work.
    let shared = c
        .query(
            "SELECT s.folder, f.modified,
                    (SELECT p.heading FROM agent_runtime.knowledge_passages p
                     WHERE p.project_id = f.project_id AND p.path = f.path AND p.heading <> ''
                     ORDER BY p.id LIMIT 1)
             FROM agent_runtime.file_shares s
             JOIN agent_runtime.knowledge_files f
               ON f.project_id = s.project_id AND f.path = s.folder
             WHERE s.project_id::text = $1 AND s.member_kind = 'agent' AND s.member_id = $2
             ORDER BY f.modified DESC, s.folder
             LIMIT 20",
            &[&project_id, &agent_id],
        )
        .await?;
    let shared: Vec<(String, i64, Option<String>)> = shared
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .filter(|(path, _, _): &(String, i64, Option<String>)| is_note(path))
        .collect();
    Ok([index_text(&folder, &notes), shared_text(&shared)]
        .into_iter()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n"))
}

/// The notes shared with the agent, as the prompt lists them.
pub fn shared_text(notes: &[(String, i64, Option<String>)]) -> String {
    if notes.is_empty() {
        return String::new();
    }
    let mut out =
        "## Notes shared with you\n\nThe people you work for shared these for your work. \
                   Open one with knowledge_read when it bears on your task.\n"
            .to_string();
    for (path, modified, heading) in notes {
        let name = path.rsplit('/').next().unwrap_or(path);
        let title = heading
            .as_deref()
            .filter(|h| !h.trim().is_empty())
            .unwrap_or_else(|| name.trim_end_matches(".md"));
        out.push_str(&format!("- {path}: {title} ({})\n", day(*modified)));
    }
    out
}

/// The index as the prompt shows it, from each note's path, the time it
/// changed in seconds and its first heading.
pub fn index_text(folder: &str, notes: &[(String, i64, Option<String>)]) -> String {
    if notes.is_empty() {
        return String::new();
    }
    let mut out = format!(
        "## Your notes\n\nWhat you keep between runs, as Markdown files in {folder}. Open one with \
         knowledge_read when it bears on your task; keep what will help next time with note_save, \
         one subject a file.\n"
    );
    for (path, modified, heading) in notes.iter().take(MAX_LISTED) {
        let name = path.rsplit('/').next().unwrap_or(path);
        let title = heading
            .as_deref()
            .filter(|h| !h.trim().is_empty())
            .unwrap_or_else(|| name.trim_end_matches(".md"));
        out.push_str(&format!("- {path}: {title} ({})\n", day(*modified)));
    }
    if notes.len() > MAX_LISTED {
        out.push_str(&format!(
            "- and {} older notes: knowledge_list names them\n",
            notes.len() - MAX_LISTED
        ));
    }
    out
}

/// A note's file: Markdown, directly in the folder of notes or below it,
/// never a hidden name.
fn is_note(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".md")
        && !path
            .split('/')
            .any(|part| part.starts_with('.') || part == ASIDE)
}

fn like_escaped(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

fn day(seconds: i64) -> String {
    DateTime::<Utc>::from_timestamp(seconds, 0)
        .unwrap_or_default()
        .format("%Y-%m-%d")
        .to_string()
}

fn today() -> String {
    Utc::now().format("%Y-%m-%d").to_string()
}

/// `text` with today's date after each list item that was not in `before`
/// and carries no date, so a fact says when it was learned. Lines already
/// there keep theirs.
pub fn dated(before: &str, text: &str, today: &str) -> String {
    let known: HashSet<&str> = before.lines().map(str::trim).collect();
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        let item = trimmed.starts_with("- ") || trimmed.starts_with("* ");
        if item && !known.contains(trimmed) && !has_date(trimmed) {
            out.push(format!("{} ({today})", line.trim_end()));
        } else {
            out.push(line.to_string());
        }
    }
    let mut joined = out.join("\n");
    if text.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

/// Whether a line ends with a date in brackets, such as `(2026-11-17)`.
fn has_date(line: &str) -> bool {
    let Some(inner) = line
        .strip_suffix(')')
        .and_then(|l| l.rsplit_once('('))
        .map(|(_, d)| d)
    else {
        return false;
    };
    inner.len() == 10
        && inner.chars().enumerate().all(|(i, ch)| {
            if i == 4 || i == 7 {
                ch == '-'
            } else {
                ch.is_ascii_digit()
            }
        })
}

/// A note's file name: one name, no folder, `.md` added.
fn note_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() || name.contains('/') || name.starts_with('.') {
        return Err("a note needs a plain name, such as customers.md".into());
    }
    Ok(if name.to_ascii_lowercase().ends_with(".md") {
        name.to_string()
    } else {
        format!("{name}.md")
    })
}

#[derive(Deserialize)]
struct Save {
    name: String,
    text: String,
}

/// `note_save`: replaces one of the run's agent's notes, or makes it, in
/// its folder of notes; list items it adds are dated. A run that read
/// outside content never gets here: its save waits for a person.
pub async fn save(
    pool: &Pool,
    broker: &broker::Client,
    run: &Run,
    arguments: &Value,
) -> ToolAnswer {
    let s: Save = match serde_json::from_value(arguments.clone()) {
        Ok(s) => s,
        Err(e) => return Ok(Err(format!("note_save's arguments: {e}"))),
    };
    let name = match note_name(&s.name) {
        Ok(n) => n,
        Err(why) => return Ok(Err(why)),
    };
    let (folder, saved) = {
        let conn = pool.get().await?;
        let saved: i64 = conn
            .query_one(
                "SELECT count(*) FROM agent_runtime.tool_calls
                 WHERE run_id::text = $1 AND tool = 'note_save'
                   AND refused_by IS NULL AND result IS NOT NULL",
                &[&run.id],
            )
            .await?
            .get(0);
        (
            folder(&**conn, &run.project_id, &run.agent_id).await?,
            saved,
        )
    };
    let Some(folder) = folder else {
        return Ok(Err(
            "this project has no knowledge store yet, so notes are kept with memory_remember"
                .into(),
        ));
    };
    if saved >= MAX_SAVES {
        return Ok(Err(format!(
            "a run saves at most {MAX_SAVES} notes; keep the ones that matter most"
        )));
    }
    let path = format!("{folder}/{name}");
    write_note(
        pool,
        broker,
        &Writer {
            project_id: &run.project_id,
            agent_id: &run.agent_id,
            run_id: &run.id,
        },
        &path,
        &s.text,
    )
    .await
}

/// Writes a note at `path` with its new list items dated, trusted; answers
/// what it was before as well as where it went.
async fn write_note(
    pool: &Pool,
    broker: &broker::Client,
    w: &Writer<'_>,
    path: &str,
    text: &str,
) -> ToolAnswer {
    let before = match knowledge::read_text(pool, broker, w.project_id, path).await? {
        Ok(b) => b,
        Err(why) => return Ok(Err(why)),
    };
    let text = dated(before.as_deref().unwrap_or_default(), text, &today());
    let answer =
        knowledge::write_as(pool, broker, w, path, &text, "trusted", before.is_none()).await?;
    Ok(answer.map(|mut v| {
        v["before"] = json!(before.unwrap_or_default());
        v
    }))
}

/// Carries out an approved `note_save`: the note the agent proposed, in
/// its own folder of notes, written as the agent's.
pub async fn save_approved(
    pool: &Pool,
    broker: &broker::Client,
    project_id: &str,
    agent_id: &str,
    run_id: &str,
    arguments: &Value,
) -> ToolAnswer {
    let s: Save = match serde_json::from_value(arguments.clone()) {
        Ok(s) => s,
        Err(e) => return Ok(Err(format!("note_save's arguments: {e}"))),
    };
    let name = match note_name(&s.name) {
        Ok(n) => n,
        Err(why) => return Ok(Err(why)),
    };
    let folder = {
        let conn = pool.get().await?;
        folder(&**conn, project_id, agent_id).await?
    };
    let Some(folder) = folder else {
        return Ok(Err("the project has no knowledge store any more".into()));
    };
    let w = Writer {
        project_id,
        agent_id,
        run_id,
    };
    write_note(pool, broker, &w, &format!("{folder}/{name}"), &s.text).await
}

#[derive(Deserialize)]
struct Forget {
    name: String,
}

/// `note_forget`: puts one of the agent's notes aside in `Put aside` of
/// its folder of notes, kept with its history, never deleted (RFC 0034
/// step 4); a taken name there is numbered. Answers where it went.
pub async fn forget(
    pool: &Pool,
    broker: &broker::Client,
    project_id: &str,
    agent_id: &str,
    arguments: &Value,
) -> ToolAnswer {
    let f: Forget = match serde_json::from_value(arguments.clone()) {
        Ok(f) => f,
        Err(e) => return Ok(Err(format!("note_forget's arguments: {e}"))),
    };
    let name = match note_name(&f.name) {
        Ok(n) => n,
        Err(why) => return Ok(Err(why)),
    };
    let (folder, taken) = {
        let conn = pool.get().await?;
        let Some(folder) = folder(&**conn, project_id, agent_id).await? else {
            return Ok(Err("this project has no knowledge store yet".into()));
        };
        let taken: Vec<String> = conn
            .query(
                "SELECT path FROM agent_runtime.knowledge_files
                 WHERE project_id::text = $1 AND path LIKE $2",
                &[&project_id, &format!("{}/{ASIDE}/%", like_escaped(&folder))],
            )
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect();
        (folder, taken)
    };
    let from = format!("{folder}/{name}");
    let stem = name.trim_end_matches(".md");
    let to = (1..)
        .map(|n| {
            if n == 1 {
                format!("{folder}/{ASIDE}/{name}")
            } else {
                format!("{folder}/{ASIDE}/{stem} ({n}).md")
            }
        })
        .find(|p| !taken.contains(p))
        .unwrap_or_default();
    let agent = crate::audit::Actor {
        kind: "agent".into(),
        id: agent_id.to_string(),
    };
    match crate::uploads::move_file(pool, broker, &agent, project_id, &from, &to).await {
        Ok(file) => Ok(Ok(json!({ "path": file.path, "from": from }))),
        Err(Error::NotFound(_)) => Ok(Err(format!("you have no note {name}"))),
        Err(Error::Invalid(why)) => Ok(Err(why)),
        Err(e) => Err(e),
    }
}

/// Where an agent's notes it put aside are kept, inside its notes.
pub const ASIDE: &str = "Put aside";

/// An agent's memory taken out (RFC 0034 step 5): its core notes and every
/// note, put-aside ones too, each by its path inside its folder of notes.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MemoryExport {
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub files: Vec<ExportedNote>,
}

/// One note taken out, by its path inside the folder of notes, such as
/// `customers.md` or `Put aside/old-prices.md`.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ExportedNote {
    pub path: String,
    pub text: String,
}

/// The most notes brought in at once.
pub const MAX_IMPORT: usize = 500;

/// Takes an agent's memory out: its core notes and the words of every note
/// in its folder of notes, without the server's headers. Reading changes
/// nothing, so nothing is recorded.
pub async fn export(
    pool: &Pool,
    broker: &broker::Client,
    project_id: &str,
    agent_id: &str,
) -> Result<MemoryExport, Error> {
    let (profile, folder, paths) = {
        let conn = pool.get().await?;
        let profile = crate::core_notes::of(&**conn, project_id, agent_id)
            .await?
            .text;
        let Some(folder) = folder(&**conn, project_id, agent_id).await? else {
            return Ok(MemoryExport {
                profile,
                files: Vec::new(),
            });
        };
        // `COLLATE "C"` sorts the paths by their bytes, so the export is the
        // same whatever locale the database was made with.
        let paths: Vec<String> = conn
            .query(
                "SELECT path FROM agent_runtime.knowledge_files
                 WHERE project_id::text = $1 AND path LIKE $2 ORDER BY path COLLATE \"C\"",
                &[&project_id, &format!("{}/%", like_escaped(&folder))],
            )
            .await?
            .iter()
            .map(|r| r.get(0))
            .collect();
        (profile, folder, paths)
    };
    let mut files = Vec::new();
    for path in paths {
        if !path.to_ascii_lowercase().ends_with(".md")
            || path.split('/').any(|p| p.starts_with('.'))
        {
            continue;
        }
        if let Ok(Some(text)) = knowledge::read_text(pool, broker, project_id, &path).await? {
            files.push(ExportedNote {
                path: path[folder.len() + 1..].to_string(),
                text,
            });
        }
    }
    Ok(MemoryExport { profile, files })
}

/// Brings memory in, as a person's: the core notes replaced when given,
/// and each note saved in the agent's folder of notes, the one there kept
/// as a version. Answers how many notes were saved. Recorded as each save
/// is, `core_notes.set` and `files.file_saved`.
pub async fn import(
    pool: &Pool,
    broker: &broker::Client,
    actor: &crate::audit::Actor,
    project_id: &str,
    agent_id: &str,
    memory: &MemoryExport,
) -> Result<usize, Error> {
    if memory.files.len() > MAX_IMPORT {
        return Err(Error::Invalid(format!(
            "at most {MAX_IMPORT} notes are brought in at once"
        )));
    }
    let folder = {
        let conn = pool.get().await?;
        folder(&**conn, project_id, agent_id).await?
    };
    if !memory.files.is_empty() && folder.is_none() {
        return Err(Error::Invalid(
            "this project has no files folder yet, so notes cannot be brought in".into(),
        ));
    }
    // Every path is checked before anything is written.
    for f in &memory.files {
        let parts: Vec<&str> = f.path.split('/').collect();
        let fine = f.path.to_ascii_lowercase().ends_with(".md")
            && parts.len() <= 2
            && parts.iter().all(|p| !p.is_empty() && !p.starts_with('.'));
        if !fine {
            return Err(Error::Invalid(format!(
                "{} is not a note's path: a name ending .md, or one folder and a name",
                f.path
            )));
        }
    }
    if !memory.profile.trim().is_empty() {
        let mut conn = pool.get().await?;
        let tx = conn.transaction().await?;
        crate::core_notes::set(&tx, actor, project_id, agent_id, &memory.profile).await?;
        tx.commit().await?;
    }
    let Some(folder) = folder else {
        return Ok(0);
    };
    for f in &memory.files {
        crate::uploads::save_text(
            pool,
            broker,
            actor,
            project_id,
            &format!("{folder}/{}", f.path),
            &f.text,
        )
        .await?;
    }
    Ok(memory.files.len())
}

/// The note a kind of memory record is kept in.
fn file_of(kind: Kind) -> Option<(&'static str, &'static str)> {
    match kind {
        Kind::Fact => Some(("facts.md", "# Facts")),
        Kind::Lesson => Some(("lessons.md", "# Lessons")),
        Kind::Preference => Some(("preferences.md", "# Preferences")),
        Kind::Episode => None,
    }
}

/// `memory_remember` when notes are files: the note is a dated line added
/// to `facts.md`, `lessons.md` or `preferences.md`.
pub async fn remember(
    pool: &Pool,
    broker: &broker::Client,
    run: &Run,
    folder: &str,
    kind: Kind,
    text: &str,
    tainted: bool,
) -> ToolAnswer {
    let Some((name, title)) = file_of(kind) else {
        return Ok(Err("episodes are written by the server".into()));
    };
    let path = format!("{folder}/{name}");
    let before = match knowledge::read_text(pool, broker, &run.project_id, &path).await? {
        Ok(b) => b,
        Err(why) => return Ok(Err(why)),
    };
    let line = text.trim().replace('\n', " ");
    let mut body = before.clone().unwrap_or_else(|| format!("{title}\n"));
    if !body.ends_with('\n') {
        body.push('\n');
    }
    body.push_str(&format!("- {line} ({})\n", today()));
    let trust = if tainted { "outside" } else { "trusted" };
    let w = Writer {
        project_id: &run.project_id,
        agent_id: &run.agent_id,
        run_id: &run.id,
    };
    knowledge::write_as(pool, broker, &w, &path, &body, trust, before.is_none()).await
}

/// Writes, once for each agent of a project with a knowledge store, its
/// trusted facts, lessons and preferences into its notes, each dated when
/// it was written, oldest first; the records stay, no longer packed.
/// Answers how many agents were moved, and why any could not be: each is
/// tried again next time.
pub async fn move_all(pool: &Pool, broker: &broker::Client) -> Result<(usize, Vec<String>), Error> {
    let waiting: Vec<(String, String)> = {
        let conn = pool.get().await?;
        conn.query(
            "SELECT m.project_id::text, m.id::text FROM agent_runtime.members m
             JOIN agent_runtime.knowledge k ON k.project_id = m.project_id
             WHERE m.kind = 'agent'
               AND NOT EXISTS (SELECT 1 FROM agent_runtime.notes_moved n
                               WHERE n.project_id = m.project_id AND n.member_id = m.id)",
            &[],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1)))
        .collect()
    };
    let (mut moved, mut failed) = (0, Vec::new());
    for (project_id, agent_id) in waiting {
        match move_one(pool, broker, &project_id, &agent_id).await {
            Ok(true) => moved += 1,
            Ok(false) => {}
            Err(e) => failed.push(format!("agent {agent_id}: {e}")),
        }
    }
    Ok((moved, failed))
}

async fn move_one(
    pool: &Pool,
    broker: &broker::Client,
    project_id: &str,
    agent_id: &str,
) -> Result<bool, Error> {
    let folder = {
        let conn = pool.get().await?;
        folder(&**conn, project_id, agent_id).await?
    };
    let Some(folder) = folder else {
        return Ok(false);
    };
    let lore = Lore::new(PgStore::new(pool.clone()));
    let scope = crate::memory::agent_scope(agent_id)?;
    let mut records = lore
        .list(
            std::slice::from_ref(&scope),
            &Filter {
                kinds: vec![Kind::Fact, Kind::Lesson, Kind::Preference],
                limit: 1000,
                ..Filter::default()
            },
        )
        .await
        .map_err(crate::memory::lore_error)?;
    records.retain(|r| r.trust == Trust::Trusted);
    records.sort_by_key(|r| r.id);
    let mut by_file: BTreeMap<&'static str, (&'static str, Vec<String>)> = BTreeMap::new();
    for r in &records {
        if let Some((name, title)) = file_of(r.kind) {
            let when: DateTime<Utc> = r.created_at.into();
            let line = r.text.trim().replace('\n', " ");
            by_file
                .entry(name)
                .or_insert((title, Vec::new()))
                .1
                .push(format!("- {line} ({})", when.format("%Y-%m-%d")));
        }
    }
    let w = Writer {
        project_id,
        agent_id,
        run_id: "",
    };
    for (name, (title, lines)) in by_file {
        let path = format!("{folder}/{name}");
        let before = match knowledge::read_text(pool, broker, project_id, &path).await? {
            Ok(b) => b,
            Err(why) => return Err(Error::Invalid(why)),
        };
        let mut body = before.clone().unwrap_or_else(|| format!("{title}\n"));
        if !body.ends_with('\n') {
            body.push('\n');
        }
        for line in lines {
            body.push_str(&line);
            body.push('\n');
        }
        if let Err(why) =
            knowledge::write_as(pool, broker, &w, &path, &body, "trusted", before.is_none()).await?
        {
            return Err(Error::Invalid(why));
        }
    }
    let conn = pool.get().await?;
    conn.execute(
        "INSERT INTO agent_runtime.notes_moved (project_id, member_id, records)
         VALUES ($1::text::uuid, $2::text::uuid, $3) ON CONFLICT DO NOTHING",
        &[&project_id, &agent_id, &(records.len() as i32)],
    )
    .await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_items_are_dated_and_old_ones_kept() {
        let before = "# Customers\n- Acme pays late (2026-10-01)\n- Bree likes calls\n";
        let after = "# Customers\n- Acme pays late (2026-10-01)\n- Bree likes calls\n- Cato wants invoices monthly\nA paragraph stays as it is.\n";
        assert_eq!(
            dated(before, after, "2026-11-17"),
            "# Customers\n- Acme pays late (2026-10-01)\n- Bree likes calls\n- Cato wants invoices monthly (2026-11-17)\nA paragraph stays as it is.\n"
        );
        assert_eq!(
            dated("", "- Dated already (2026-01-02)", "2026-11-17"),
            "- Dated already (2026-01-02)"
        );
    }

    #[test]
    fn the_index_lists_notes_newest_first_with_their_titles() {
        assert_eq!(index_text("Agents/Bella/Memory", &[]), "");
        let notes = vec![
            (
                "Agents/Bella/Memory/customers.md".to_string(),
                1_763_337_600,
                Some("Customers".to_string()),
            ),
            (
                "Agents/Bella/Memory/how-we-post.md".to_string(),
                1_760_000_000,
                None,
            ),
        ];
        let text = index_text("Agents/Bella/Memory", &notes);
        assert!(text.starts_with("## Your notes"));
        assert!(text.contains("- Agents/Bella/Memory/customers.md: Customers (2025-11-17)"));
        assert!(text.contains("- Agents/Bella/Memory/how-we-post.md: how-we-post (2025-10-09)"));
    }

    #[test]
    fn a_note_has_one_plain_name() {
        assert_eq!(note_name("customers").unwrap(), "customers.md");
        assert_eq!(note_name("Plan.MD").unwrap(), "Plan.MD");
        assert!(note_name("../x").is_err());
        assert!(note_name(".hidden").is_err());
        assert!(is_note("Agents/Bella/Memory/a.md"));
        assert!(!is_note("Agents/Bella/Memory/.versions/a.md"));
    }
}
