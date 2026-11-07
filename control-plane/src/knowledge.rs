//! A project's knowledge (RFC 0020): a folder of Markdown files that the
//! project's agents search, read, list and add to, each within the areas a
//! person gave it.
//!
//! The files are the knowledge. The server keeps only an index over them,
//! passages cut at headings and searched with Postgres's full-text search,
//! which it can always build again. The folder is reached through the
//! broker, which keeps every path inside it. The folder is asked what
//! changed only when an agent uses the store, at most once a minute: no
//! timer, nothing while no agent works.
//!
//! An area is a folder of the store, such as `research` or
//! `departments/marketing`, or `*` for the whole store; a grant to an area
//! covers the areas inside it. No agent has an area until a person gives
//! it one.

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::broker::{self, KnowledgePlace, KnowledgeRead, KnowledgeWrite, KnownFile};
use crate::runs::Run;

/// How long the folder is not asked again after it was.
pub const CHECK_EVERY_SECONDS: i64 = 60;

/// The most passages a search answers, and their characters together.
pub const SEARCH_PASSAGES: usize = 5;
pub const SEARCH_CHARACTERS: usize = 4_000;

/// The most characters of one passage.
pub const PASSAGE_CHARACTERS: usize = 1_500;

/// The most files a listing answers.
pub const LIST_FILES: usize = 200;

/// The files read from the folder in one call to the broker.
const READ_BATCH: usize = 50;

/// The area that is the whole store.
pub const EVERYTHING: &str = "*";

/// A part of the store an agent was given.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Area {
    pub area: String,
    /// Read and change; otherwise read only.
    #[serde(default)]
    pub change: bool,
}

/// What a project's store is.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Store {
    /// The folder connection it is kept in; none until a person sets it.
    pub place: Option<String>,
    pub files: i64,
    pub passages: i64,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub checked_at: Option<DateTime<Utc>>,
}

/// The project's store.
pub async fn store<C: GenericClient>(c: &C, project_id: &str) -> Result<Store, Error> {
    let row = c
        .query_opt(
            "SELECT place, checked_at FROM agent_runtime.knowledge WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?;
    let counts = c
        .query_one(
            "SELECT (SELECT count(*) FROM agent_runtime.knowledge_files WHERE project_id::text = $1),
                    (SELECT count(*) FROM agent_runtime.knowledge_passages WHERE project_id::text = $1)",
            &[&project_id],
        )
        .await?;
    Ok(Store {
        place: row.as_ref().map(|r| r.get(0)),
        checked_at: row.and_then(|r| r.get(1)),
        files: counts.get(0),
        passages: counts.get(1),
    })
}

/// Keeps the store in the folder connection `place`: one that may change
/// exactly one folder. Moving it forgets the index, which the next use
/// builds from the new folder. Recorded as `knowledge.place_set`.
pub async fn set_place(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    place: &str,
) -> Result<Store, Error> {
    let program = crate::mcp::program(tx, project_id, place)
        .await?
        .ok_or_else(|| {
            Error::Invalid(format!(
                "{place} is not a folder connection of this project"
            ))
        })?;
    if program.change.len() != 1 {
        return Err(Error::Invalid(format!(
            "{place} may change {} folders: knowledge is kept in a connection that may change exactly one",
            program.change.len()
        )));
    }
    let before: Option<String> = tx
        .query_opt(
            "SELECT place FROM agent_runtime.knowledge WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?
        .map(|r| r.get(0));
    if before.as_deref() != Some(place) {
        forget_index(tx, project_id).await?;
    }
    tx.execute(
        "INSERT INTO agent_runtime.knowledge (project_id, place) VALUES ($1::text::uuid, $2)
         ON CONFLICT (project_id) DO UPDATE SET place = EXCLUDED.place,
             checked_at = CASE WHEN agent_runtime.knowledge.place = EXCLUDED.place
                               THEN agent_runtime.knowledge.checked_at END",
        &[&project_id, &place],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "knowledge.place_set".into(),
            target_kind: "knowledge".into(),
            target_id: place.into(),
            data: audit::data(&json!({ "before": before })),
        },
    )
    .await?;
    store(tx, project_id).await
}

/// Forgets the index, which the next use builds again from the files.
/// Recorded as `knowledge.rebuilt`.
pub async fn rebuild(tx: &Transaction<'_>, actor: &Actor, project_id: &str) -> Result<(), Error> {
    forget_index(tx, project_id).await?;
    tx.execute(
        "UPDATE agent_runtime.knowledge SET checked_at = NULL WHERE project_id::text = $1",
        &[&project_id],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "knowledge.rebuilt".into(),
            target_kind: "knowledge".into(),
            target_id: project_id.into(),
            data: audit::data(&json!({})),
        },
    )
    .await?;
    Ok(())
}

async fn forget_index(tx: &Transaction<'_>, project_id: &str) -> Result<(), Error> {
    tx.execute(
        "DELETE FROM agent_runtime.knowledge_files WHERE project_id::text = $1",
        &[&project_id],
    )
    .await?;
    Ok(())
}

/// An area's name, checked: a folder path of plain names, or `*`.
fn checked_area(area: &str) -> Result<String, Error> {
    let area = area.trim().trim_matches('/');
    if area == EVERYTHING {
        return Ok(area.into());
    }
    let fine = !area.is_empty()
        && area.len() <= 200
        && area.split('/').all(|part| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .chars()
                    .all(|c| c.is_alphanumeric() || " -_".contains(c))
        });
    if fine {
        Ok(area.into())
    } else {
        Err(Error::Invalid(format!(
            "{area:?} is not an area: a folder of the store, such as research or departments/marketing, or * for all of it"
        )))
    }
}

/// The areas an agent was given.
pub async fn areas<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: &str,
) -> Result<Vec<Area>, Error> {
    let rows = c
        .query(
            "SELECT area, change FROM agent_runtime.knowledge_areas
             WHERE project_id::text = $1 AND agent_id::text = $2 ORDER BY area",
            &[&project_id, &agent_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| Area {
            area: r.get(0),
            change: r.get(1),
        })
        .collect())
}

/// Gives an agent exactly `areas`, replacing what it had. Recorded as
/// `knowledge.areas_set`, with the areas before and after.
pub async fn set_areas(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    agent_id: &str,
    given: &[Area],
) -> Result<Vec<Area>, Error> {
    crate::agents::get(tx, project_id, agent_id).await?;
    let mut wanted: Vec<Area> = Vec::new();
    for a in given {
        let area = checked_area(&a.area)?;
        match wanted.iter_mut().find(|w| w.area == area) {
            Some(w) => w.change |= a.change,
            None => wanted.push(Area {
                area,
                change: a.change,
            }),
        }
    }
    wanted.sort_by(|a, b| a.area.cmp(&b.area));
    let before = areas(tx, project_id, agent_id).await?;
    tx.execute(
        "DELETE FROM agent_runtime.knowledge_areas
         WHERE project_id::text = $1 AND agent_id::text = $2",
        &[&project_id, &agent_id],
    )
    .await?;
    for a in &wanted {
        tx.execute(
            "INSERT INTO agent_runtime.knowledge_areas (project_id, agent_id, area, change)
             VALUES ($1::text::uuid, $2::text::uuid, $3, $4)",
            &[&project_id, &agent_id, &a.area, &a.change],
        )
        .await?;
    }
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "knowledge.areas_set".into(),
            target_kind: "agent".into(),
            target_id: agent_id.into(),
            data: audit::data(&json!({ "before": before, "after": wanted })),
        },
    )
    .await?;
    Ok(wanted)
}

/// Whether `path` is in `area`.
fn in_area(path: &str, area: &str) -> bool {
    area == EVERYTHING
        || path == area
        || path
            .strip_prefix(area)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn may_read(areas: &[Area], path: &str) -> bool {
    areas.iter().any(|a| in_area(path, &a.area))
}

fn may_change(areas: &[Area], path: &str) -> bool {
    areas.iter().any(|a| a.change && in_area(path, &a.area))
}

/// A file's header, the lines between a first `---` and the next, as
/// `name: value`; and the text after it.
fn header(text: &str) -> (Map<String, Value>, &str) {
    let mut fields = Map::new();
    let Some(rest) = text.strip_prefix("---\n") else {
        return (fields, text);
    };
    let Some(end) = rest.find("\n---") else {
        return (fields, text);
    };
    for line in rest[..end].lines() {
        if let Some((k, v)) = line.split_once(':') {
            fields.insert(k.trim().into(), Value::String(v.trim().into()));
        }
    }
    let body = &rest[end + 4..];
    (fields, body.strip_prefix('\n').unwrap_or(body))
}

/// A file's trust: outside content when its header says so.
fn trust_of(text: &str) -> &'static str {
    let (fields, _) = header(text);
    match fields.get("trust").and_then(Value::as_str) {
        Some("outside") => "outside",
        _ => "trusted",
    }
}

/// A file cut into passages at its headings, each under its heading path
/// (`Pricing › Refunds`) and at most [`PASSAGE_CHARACTERS`], a long
/// section cut again at paragraphs.
pub fn passages(text: &str) -> Vec<(String, String)> {
    let (_, body) = header(text);
    let mut out = Vec::new();
    let mut path: Vec<(usize, String)> = Vec::new();
    let mut section = String::new();
    let mut fence = false;
    let flush =
        |path: &[(usize, String)], section: &mut String, out: &mut Vec<(String, String)>| {
            let heading = path
                .iter()
                .map(|(_, h)| h.as_str())
                .collect::<Vec<_>>()
                .join(" › ");
            for piece in cut(section.trim()) {
                out.push((heading.clone(), piece));
            }
            section.clear();
        };
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        let level = line.chars().take_while(|c| *c == '#').count();
        let is_heading = !fence && (1..=6).contains(&level) && line[level..].starts_with(' ');
        if is_heading {
            flush(&path, &mut section, &mut out);
            path.retain(|(l, _)| *l < level);
            path.push((level, line[level..].trim().to_string()));
        } else {
            section.push_str(line);
            section.push('\n');
        }
    }
    flush(&path, &mut section, &mut out);
    out
}

/// Text cut at paragraphs into pieces of at most [`PASSAGE_CHARACTERS`];
/// a paragraph longer than that is cut at a character boundary.
fn cut(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut pieces = Vec::new();
    let mut piece = String::new();
    for para in text.split("\n\n").map(str::trim).filter(|p| !p.is_empty()) {
        let mut para = para;
        while para.chars().count() > PASSAGE_CHARACTERS {
            if !piece.is_empty() {
                pieces.push(std::mem::take(&mut piece));
            }
            let at = para
                .char_indices()
                .nth(PASSAGE_CHARACTERS)
                .map_or(para.len(), |(i, _)| i);
            pieces.push(para[..at].to_string());
            para = &para[at..];
        }
        if piece.chars().count() + para.chars().count() + 2 > PASSAGE_CHARACTERS {
            pieces.push(std::mem::take(&mut piece));
        }
        if !piece.is_empty() {
            piece.push_str("\n\n");
        }
        piece.push_str(para);
    }
    if !piece.is_empty() {
        pieces.push(piece);
    }
    pieces
}

/// Indexes one file again: its row and its passages replaced.
async fn index_file(
    tx: &Transaction<'_>,
    project_id: &str,
    file: &KnownFile,
    text: &str,
) -> Result<(), Error> {
    tx.execute(
        "DELETE FROM agent_runtime.knowledge_files WHERE project_id::text = $1 AND path = $2",
        &[&project_id, &file.path],
    )
    .await?;
    let (size, modified) = (file.size as i64, file.modified as i64);
    tx.execute(
        "INSERT INTO agent_runtime.knowledge_files (project_id, path, size, modified, trust)
         VALUES ($1::text::uuid, $2, $3, $4, $5)",
        &[&project_id, &file.path, &size, &modified, &trust_of(text)],
    )
    .await?;
    for (heading, body) in passages(text) {
        tx.execute(
            "INSERT INTO agent_runtime.knowledge_passages (project_id, path, heading, body)
             VALUES ($1::text::uuid, $2, $3, $4)",
            &[&project_id, &file.path, &heading, &body],
        )
        .await?;
    }
    Ok(())
}

/// Brings the index up to date with the folder, unless it was asked less
/// than a minute ago: answers how many files were indexed again or
/// forgotten. `Ok(Err)` when there is no store or the folder cannot be
/// read, for the agent to be told.
pub async fn refresh(
    pool: &Pool,
    broker: &broker::Client,
    project_id: &str,
) -> Result<Result<usize, String>, Error> {
    // Claimed in a transaction of its own, so two runs asking at once ask
    // the folder once.
    let place = {
        let mut conn = pool.get().await?;
        let tx = conn.transaction().await?;
        let row = tx
            .query_opt(
                "SELECT place, checked_at > now() - make_interval(secs => $2)
                 FROM agent_runtime.knowledge WHERE project_id::text = $1 FOR UPDATE",
                &[&project_id, &(CHECK_EVERY_SECONDS as f64)],
            )
            .await?;
        let Some(row) = row else {
            return Ok(Err(
                "this project has no knowledge store yet: a person chooses its folder".into(),
            ));
        };
        let place: String = row.get(0);
        if row.get::<_, Option<bool>>(1) == Some(true) {
            return Ok(Ok(0));
        }
        tx.execute(
            "UPDATE agent_runtime.knowledge SET checked_at = now() WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?;
        tx.commit().await?;
        place
    };
    let on_disk = match broker
        .knowledge_scan(&KnowledgePlace {
            project_id: project_id.into(),
            place: place.clone(),
        })
        .await
    {
        Ok(files) => files,
        Err(why) => return Ok(Err(format!("the knowledge folder cannot be read: {why}"))),
    };
    let known: Vec<(String, i64, i64)> = {
        let conn = pool.get().await?;
        conn.query(
            "SELECT path, size, modified FROM agent_runtime.knowledge_files
             WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?
        .iter()
        .map(|r| (r.get(0), r.get(1), r.get(2)))
        .collect()
    };
    let gone: Vec<String> = known
        .iter()
        .filter(|(p, _, _)| !on_disk.iter().any(|f| &f.path == p))
        .map(|(p, _, _)| p.clone())
        .collect();
    let changed: Vec<&KnownFile> = on_disk
        .iter()
        .filter(|f| {
            !known.iter().any(|(p, size, modified)| {
                *p == f.path && *size == f.size as i64 && *modified == f.modified as i64
            })
        })
        .collect();
    let mut conn = pool.get().await?;
    if !gone.is_empty() {
        conn.execute(
            "DELETE FROM agent_runtime.knowledge_files
             WHERE project_id::text = $1 AND path = ANY($2)",
            &[&project_id, &gone],
        )
        .await?;
    }
    for batch in changed.chunks(READ_BATCH) {
        let read = broker
            .knowledge_read(&KnowledgeRead {
                project_id: project_id.into(),
                place: place.clone(),
                paths: batch.iter().map(|f| f.path.clone()).collect(),
            })
            .await;
        let read = match read {
            Ok(r) => r,
            Err(why) => return Ok(Err(format!("the knowledge folder cannot be read: {why}"))),
        };
        let tx = conn.transaction().await?;
        for (file, got) in batch.iter().zip(read) {
            // A file that cannot be read is indexed without passages, so it
            // is listed and not read again until it changes.
            index_file(&tx, project_id, file, got.text.as_deref().unwrap_or("")).await?;
        }
        tx.commit().await?;
    }
    Ok(Ok(gone.len() + changed.len()))
}

/// What a tool answers: its answer, or a refusal the agent can act on.
type ToolAnswer = Result<Result<Value, String>, Error>;

fn when(seconds: i64) -> String {
    DateTime::<Utc>::from_timestamp(seconds, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// The run's agent's areas, and the store brought up to date: what every
/// tool begins with.
async fn begin(
    pool: &Pool,
    broker: &broker::Client,
    run: &Run,
) -> Result<Result<(Vec<Area>, usize), String>, Error> {
    let given = {
        let conn = pool.get().await?;
        areas(&**conn, &run.project_id, &run.agent_id).await?
    };
    if given.is_empty() {
        return Ok(Err(
            "you were given no part of the knowledge store: a person gives areas".into(),
        ));
    }
    Ok(refresh(pool, broker, &run.project_id)
        .await?
        .map(|updated| (given, updated)))
}

#[derive(Deserialize)]
struct Search {
    query: String,
    #[serde(default)]
    area: Option<String>,
}

/// `knowledge_search`: the passages that best match some words, in the
/// areas the agent may read.
pub async fn search(
    pool: &Pool,
    broker: &broker::Client,
    run: &Run,
    arguments: &Value,
) -> ToolAnswer {
    let s: Search = match serde_json::from_value(arguments.clone()) {
        Ok(s) => s,
        Err(e) => return Ok(Err(format!("knowledge_search's arguments: {e}"))),
    };
    let (given, updated) = match begin(pool, broker, run).await? {
        Ok(b) => b,
        Err(why) => return Ok(Err(why)),
    };
    let within: Vec<String> = match &s.area {
        Some(a) => {
            let a = match checked_area(a) {
                Ok(a) => a,
                Err(e) => return Ok(Err(e.to_string())),
            };
            if !given
                .iter()
                .any(|g| in_area(&a, &g.area) || g.area == EVERYTHING)
            {
                return Ok(Err(format!("{a} is not an area you may read")));
            }
            vec![a]
        }
        None => given.iter().map(|g| g.area.clone()).collect(),
    };
    let everything = within.iter().any(|a| a == EVERYTHING);
    let conn = pool.get().await?;
    let rows = conn
        .query(
            "SELECT p.path, p.heading, p.body, f.modified, f.trust
             FROM agent_runtime.knowledge_passages p
             JOIN agent_runtime.knowledge_files f USING (project_id, path),
                  websearch_to_tsquery('english', $2) q
             WHERE p.project_id::text = $1 AND p.words @@ q
               AND ($3 OR EXISTS (SELECT 1 FROM unnest($4::text[]) a
                                  WHERE p.path = a OR starts_with(p.path, a || '/')))
             ORDER BY ts_rank(p.words, q) DESC, f.modified DESC, p.id
             LIMIT 50",
            &[&run.project_id, &s.query, &everything, &within],
        )
        .await?;
    let mut found = Vec::new();
    let mut characters = 0;
    for r in &rows {
        let path: String = r.get(0);
        if !may_read(&given, &path) {
            continue;
        }
        let body: String = r.get(2);
        let size = body.chars().count();
        if found.len() == SEARCH_PASSAGES || characters + size > SEARCH_CHARACTERS {
            break;
        }
        characters += size;
        found.push(json!({
            "path": path,
            "heading": r.get::<_, String>(1),
            "text": body,
            "changed": when(r.get(3)),
            "trust": r.get::<_, String>(4),
        }));
    }
    Ok(Ok(json!({ "passages": found, "updated": updated })))
}

#[derive(Deserialize)]
struct Read {
    path: String,
}

/// `knowledge_read`: a whole file in an area the agent may read.
pub async fn read(
    pool: &Pool,
    broker: &broker::Client,
    run: &Run,
    arguments: &Value,
) -> ToolAnswer {
    let r: Read = match serde_json::from_value(arguments.clone()) {
        Ok(r) => r,
        Err(e) => return Ok(Err(format!("knowledge_read's arguments: {e}"))),
    };
    let path = r.path.trim().trim_matches('/').to_string();
    let (given, _) = match begin(pool, broker, run).await? {
        Ok(b) => b,
        Err(why) => return Ok(Err(why)),
    };
    if !may_read(&given, &path) {
        return Ok(Err(format!("{path} is not in an area you may read")));
    }
    let (place, trust, modified) = {
        let conn = pool.get().await?;
        let place: String = conn
            .query_one(
                "SELECT place FROM agent_runtime.knowledge WHERE project_id::text = $1",
                &[&run.project_id],
            )
            .await?
            .get(0);
        let Some(f) = conn
            .query_opt(
                "SELECT trust, modified FROM agent_runtime.knowledge_files
                 WHERE project_id::text = $1 AND path = $2",
                &[&run.project_id, &path],
            )
            .await?
        else {
            return Ok(Err(format!("{path} is not in the knowledge store")));
        };
        (place, f.get::<_, String>(0), f.get::<_, i64>(1))
    };
    let got = broker
        .knowledge_read(&KnowledgeRead {
            project_id: run.project_id.clone(),
            place,
            paths: vec![path.clone()],
        })
        .await;
    match got.map(|mut g| g.pop()) {
        Ok(Some(g)) => match g.text {
            Some(text) => Ok(Ok(json!({
                "path": path,
                "text": text,
                "changed": when(modified),
                "trust": trust,
            }))),
            None => Ok(Err(g
                .why
                .unwrap_or_else(|| format!("{path} cannot be read")))),
        },
        Ok(None) => Ok(Err(format!("{path} cannot be read"))),
        Err(why) => Ok(Err(format!("the knowledge folder cannot be read: {why}"))),
    }
}

#[derive(Deserialize)]
struct List {
    #[serde(default)]
    area: Option<String>,
}

/// `knowledge_list`: the files of the areas the agent may read, or of one
/// of them, newest first.
pub async fn list(
    pool: &Pool,
    broker: &broker::Client,
    run: &Run,
    arguments: &Value,
) -> ToolAnswer {
    let l: List = match serde_json::from_value(arguments.clone()) {
        Ok(l) => l,
        Err(e) => return Ok(Err(format!("knowledge_list's arguments: {e}"))),
    };
    let (given, updated) = match begin(pool, broker, run).await? {
        Ok(b) => b,
        Err(why) => return Ok(Err(why)),
    };
    let area = match l.area.as_deref().map(checked_area).transpose() {
        Ok(a) => a,
        Err(e) => return Ok(Err(e.to_string())),
    };
    let conn = pool.get().await?;
    let rows = conn
        .query(
            "SELECT path, size, modified, trust FROM agent_runtime.knowledge_files
             WHERE project_id::text = $1 ORDER BY modified DESC, path",
            &[&run.project_id],
        )
        .await?;
    let files: Vec<Value> = rows
        .iter()
        .filter(|r| {
            let path: String = r.get(0);
            may_read(&given, &path) && area.as_deref().is_none_or(|a| in_area(&path, a))
        })
        .take(LIST_FILES)
        .map(|r| {
            json!({
                "path": r.get::<_, String>(0),
                "bytes": r.get::<_, i64>(1),
                "changed": when(r.get(2)),
                "trust": r.get::<_, String>(3),
            })
        })
        .collect();
    Ok(Ok(json!({ "files": files, "updated": updated })))
}

#[derive(Deserialize)]
struct Save {
    path: String,
    text: String,
}

/// `knowledge_save`: writes a Markdown file into an area the agent may
/// change, with a header naming the agent, the run and its trust; indexed
/// at once. Recorded as `knowledge.saved`.
pub async fn save(
    pool: &Pool,
    broker: &broker::Client,
    run: &Run,
    arguments: &Value,
) -> ToolAnswer {
    let s: Save = match serde_json::from_value(arguments.clone()) {
        Ok(s) => s,
        Err(e) => return Ok(Err(format!("knowledge_save's arguments: {e}"))),
    };
    let path = s.path.trim().trim_matches('/').to_string();
    let (given, _) = match begin(pool, broker, run).await? {
        Ok(b) => b,
        Err(why) => return Ok(Err(why)),
    };
    if !may_change(&given, &path) {
        return Ok(Err(format!("{path} is not in an area you may change")));
    }
    let (place, tainted) = {
        let conn = pool.get().await?;
        let place: String = conn
            .query_one(
                "SELECT place FROM agent_runtime.knowledge WHERE project_id::text = $1",
                &[&run.project_id],
            )
            .await?
            .get(0);
        (place, crate::memory::tainted(&**conn, run).await?)
    };
    let trust = if tainted { "outside" } else { "trusted" };
    // The agent's own header, if it wrote one, is replaced by the server's.
    let (_, body) = header(&s.text);
    let text = format!(
        "---\nwritten_by: {}\nrun: {}\ntrust: {trust}\nwritten_at: {}\n---\n{}",
        run.agent_id,
        run.id,
        Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        body.trim_start()
    );
    let written = broker
        .knowledge_write(&KnowledgeWrite {
            project_id: run.project_id.clone(),
            place,
            path: path.clone(),
            text: text.clone(),
        })
        .await;
    let file = match written {
        Ok(f) => f,
        Err(why) => return Ok(Err(why)),
    };
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    index_file(&tx, &run.project_id, &file, &text).await?;
    audit::append(
        &tx,
        &run.project_id,
        Entry {
            actor: Actor {
                kind: "agent".into(),
                id: run.agent_id.clone(),
            },
            action: "knowledge.saved".into(),
            target_kind: "knowledge_file".into(),
            target_id: path.clone(),
            data: audit::data(&json!({ "run": run.id, "bytes": file.size, "trust": trust })),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Ok(
        json!({ "path": path, "bytes": file.size, "trust": trust }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_cut_at_its_headings() {
        let text = "---\ntrust: outside\n---\n# Pricing\nWe sell two plans.\n\n## Refunds\nWithin 30 days.\n```\n# not a heading\n```\n# Brand\nCalm.\n";
        let got = passages(text);
        assert_eq!(
            got,
            [
                ("Pricing".to_string(), "We sell two plans.".to_string()),
                (
                    "Pricing › Refunds".to_string(),
                    "Within 30 days.\n```\n# not a heading\n```".to_string()
                ),
                ("Brand".to_string(), "Calm.".to_string()),
            ]
        );
        assert_eq!(trust_of(text), "outside");
        assert_eq!(trust_of("# Plain"), "trusted");
    }

    #[test]
    fn a_long_section_is_cut_at_paragraphs() {
        let para = "word ".repeat(200);
        let text = format!("# Long\n{para}\n\n{para}\n\n{para}");
        let got = passages(&text);
        assert!(got.len() >= 3, "{}", got.len());
        assert!(
            got.iter()
                .all(|(_, t)| t.chars().count() <= PASSAGE_CHARACTERS)
        );
    }

    #[test]
    fn areas_hold_their_folders() {
        assert!(in_area("research/acme.md", "research"));
        assert!(!in_area("researchers/acme.md", "research"));
        assert!(in_area("departments/marketing/brief.md", "departments"));
        assert!(in_area("anything.md", EVERYTHING));
        let given = [
            Area {
                area: "company".into(),
                change: false,
            },
            Area {
                area: "research".into(),
                change: true,
            },
        ];
        assert!(may_read(&given, "company/prices.md"));
        assert!(!may_change(&given, "company/prices.md"));
        assert!(may_change(&given, "research/acme.md"));
        assert!(!may_read(&given, "finance/q3.md"));
        for bad in ["", "../up", ".versions", "a//b", "a/.b"] {
            assert!(checked_area(bad).is_err(), "{bad}");
        }
        assert_eq!(checked_area("/research/").unwrap(), "research");
    }
}
