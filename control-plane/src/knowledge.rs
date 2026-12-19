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
//! Who reaches which file is RFC 0023's shares (`crate::files`): an agent
//! reaches its own folder and the folders shared with it. RFC 0020's areas
//! remain as a way to read and set an agent's own shares: an area is a
//! folder shared with the agent by name, `*` the whole store.

use chrono::{DateTime, Utc};
use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio_postgres::{GenericClient, Transaction};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::broker::{self, KnowledgePlace, KnowledgeRead, KnowledgeWrite, KnownFile};
use crate::files::{self, Access, Role};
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

/// Whether `place` is a bucket connection of the project (RFC 0072).
pub async fn is_bucket<C: GenericClient>(
    c: &C,
    project_id: &str,
    place: &str,
) -> Result<bool, Error> {
    match crate::connectors::connection(c, project_id, place).await {
        Ok((_, connector)) => Ok(connector.name == crate::connectors::BUCKET),
        Err(Error::NotFound(_)) => Ok(false),
        Err(e) => Err(e),
    }
}

/// Keeps the store in `place`: a folder connection that may change exactly
/// one folder, or a bucket connection (RFC 0072), whose key and bucket the
/// caller has the broker check first. Moving it forgets the index, which
/// the next use builds from the new place. Recorded as
/// `knowledge.place_set`.
pub async fn set_place(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    place: &str,
) -> Result<Store, Error> {
    match crate::mcp::program(tx, project_id, place).await? {
        Some(program) if program.change.len() != 1 => {
            return Err(Error::Invalid(format!(
                "{place} may change {} folders: knowledge is kept in a connection that may change exactly one",
                program.change.len()
            )));
        }
        Some(_) => {}
        None if is_bucket(tx, project_id, place).await? => {}
        None => {
            return Err(Error::Invalid(format!(
                "{place} is not a folder or bucket connection of this project"
            )));
        }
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

/// The areas an agent was given: the folders shared with it by name,
/// `*` for the whole store, `change` for a role that may change.
pub async fn areas<C: GenericClient>(
    c: &C,
    project_id: &str,
    agent_id: &str,
) -> Result<Vec<Area>, Error> {
    let rows = c
        .query(
            "SELECT folder, role FROM agent_runtime.file_shares
             WHERE project_id::text = $1 AND member_kind = 'agent' AND member_id = $2
             ORDER BY folder",
            &[&project_id, &agent_id],
        )
        .await?;
    Ok(rows
        .iter()
        .map(|r| {
            let folder: String = r.get(0);
            let role: String = r.get(1);
            Area {
                area: if folder.is_empty() {
                    EVERYTHING.into()
                } else {
                    folder
                },
                change: role != "read",
            }
        })
        .collect())
}

/// Gives an agent exactly `areas` as shares by name, replacing those it
/// had by name: `change` as the role `change`, else `read`. Recorded as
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
        "DELETE FROM agent_runtime.file_shares
         WHERE project_id::text = $1 AND member_kind = 'agent' AND member_id = $2",
        &[&project_id, &agent_id],
    )
    .await?;
    for a in &wanted {
        let folder = if a.area == EVERYTHING {
            ""
        } else {
            a.area.as_str()
        };
        let role = if a.change { Role::Change } else { Role::Read };
        tx.execute(
            "INSERT INTO agent_runtime.file_shares (project_id, folder, member_kind, member_id, role)
             VALUES ($1::text::uuid, $2, 'agent', $3, $4)",
            &[&project_id, &folder, &agent_id, &role.as_str()],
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

/// Whether the index reads a file's words: Markdown or plain text. Any
/// other kind is listed, never read into the index.
pub fn is_text(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".markdown") || lower.ends_with(".txt")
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

/// A file's trust: outside content when its header says so. Read more
/// freely than [`header`], as an editor may have rewritten it: any trust but
/// `trusted` counts as outside, however the header's lines end.
fn trust_of(text: &str) -> &'static str {
    let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim);
    if lines.next() != Some("---") {
        return "trusted";
    }
    let outside = lines.take_while(|l| *l != "---").any(|l| {
        l.split_once(':').is_some_and(|(name, value)| {
            name.trim().eq_ignore_ascii_case("trust")
                && !value
                    .trim()
                    .trim_matches(['"', '\''])
                    .eq_ignore_ascii_case("trusted")
        })
    });
    if outside { "outside" } else { "trusted" }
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
pub(crate) async fn index_file(
    tx: &Transaction<'_>,
    project_id: &str,
    file: &KnownFile,
    text: &str,
    made_by: Option<&str>,
) -> Result<(), Error> {
    // Updated in place, so who made a file outlives its being indexed
    // again after an edit by hand.
    let (size, modified) = (file.size as i64, file.modified as i64);
    tx.execute(
        "INSERT INTO agent_runtime.knowledge_files (project_id, path, size, modified, trust, made_by)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6)
         ON CONFLICT (project_id, path) DO UPDATE SET size = EXCLUDED.size,
             modified = EXCLUDED.modified, trust = EXCLUDED.trust, indexed_at = now(),
             made_by = coalesce(EXCLUDED.made_by, agent_runtime.knowledge_files.made_by)",
        &[&project_id, &file.path, &size, &modified, &trust_of(text), &made_by],
    )
    .await?;
    tx.execute(
        "DELETE FROM agent_runtime.knowledge_passages WHERE project_id::text = $1 AND path = $2",
        &[&project_id, &file.path],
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
    // A file the index cannot read, such as a PDF or a picture, is listed
    // without passages.
    let (texts, others): (Vec<&KnownFile>, Vec<&KnownFile>) =
        changed.into_iter().partition(|f| is_text(&f.path));
    if !others.is_empty() {
        let tx = conn.transaction().await?;
        for file in &others {
            index_file(&tx, project_id, file, "", None).await?;
        }
        tx.commit().await?;
    }
    for batch in texts.chunks(READ_BATCH) {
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
            index_file(
                &tx,
                project_id,
                file,
                got.text.as_deref().unwrap_or(""),
                None,
            )
            .await?;
        }
        tx.commit().await?;
    }
    Ok(Ok(gone.len() + texts.len() + others.len()))
}

/// What a tool answers: its answer, or a refusal the agent can act on.
type ToolAnswer = Result<Result<Value, String>, Error>;

fn when(seconds: i64) -> String {
    DateTime::<Utc>::from_timestamp(seconds, 0)
        .unwrap_or_default()
        .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

/// What the run's agent may reach, and the store brought up to date:
/// what every tool begins with.
async fn begin(
    pool: &Pool,
    broker: &broker::Client,
    run: &Run,
) -> Result<Result<(Access, usize), String>, Error> {
    let access = {
        let conn = pool.get().await?;
        files::access(&**conn, &run.project_id, &run.agent_id).await?
    };
    Ok(refresh(pool, broker, &run.project_id)
        .await?
        .map(|updated| (access, updated)))
}

/// The folder a tool was asked about, `folder` or the older `area`.
fn asked_folder(folder: Option<&str>) -> Result<Option<String>, String> {
    match folder {
        None => Ok(None),
        Some(f) if f.trim() == EVERYTHING => Ok(None),
        Some(f) => files::checked_folder(f)
            .map(Some)
            .map_err(|e| e.to_string()),
    }
}

/// Whether `path` is `folder` or inside it.
fn within(path: &str, folder: &str) -> bool {
    folder.is_empty()
        || path == folder
        || path
            .strip_prefix(folder)
            .is_some_and(|rest| rest.starts_with('/'))
}

#[derive(Deserialize)]
struct Search {
    query: String,
    #[serde(default, alias = "area")]
    folder: Option<String>,
}

/// `knowledge_search`: the passages that best match some words, in the
/// files the agent may read, or in one folder of them.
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
    let folder = match asked_folder(s.folder.as_deref()) {
        Ok(f) => f.unwrap_or_default(),
        Err(why) => return Ok(Err(why)),
    };
    let (access, updated) = match begin(pool, broker, run).await? {
        Ok(b) => b,
        Err(why) => return Ok(Err(why)),
    };
    let conn = pool.get().await?;
    let rows = conn
        .query(
            "SELECT p.path, p.heading, p.body, f.modified, f.trust
             FROM agent_runtime.knowledge_passages p
             JOIN agent_runtime.knowledge_files f USING (project_id, path),
                  websearch_to_tsquery('english', $2) q
             WHERE p.project_id::text = $1 AND p.words @@ q
               AND ($3 = '' OR p.path = $3 OR starts_with(p.path, $3 || '/'))
             ORDER BY ts_rank(p.words, q) DESC, f.modified DESC, p.id
             LIMIT 200",
            &[&run.project_id, &s.query, &folder],
        )
        .await?;
    let mut found = Vec::new();
    let mut characters = 0;
    for r in &rows {
        let path: String = r.get(0);
        if !access.may_read(&path) {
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

/// `knowledge_read`: a whole text file the agent may read.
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
    let (access, _) = match begin(pool, broker, run).await? {
        Ok(b) => b,
        Err(why) => return Ok(Err(why)),
    };
    if !access.may_read(&path) {
        return Ok(Err(format!("{path} is not in a folder you may read")));
    }
    let (place, trust, modified, bytes) = {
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
                "SELECT trust, modified, size FROM agent_runtime.knowledge_files
                 WHERE project_id::text = $1 AND path = $2",
                &[&run.project_id, &path],
            )
            .await?
        else {
            return Ok(Err(format!("{path} is not in the files")));
        };
        (
            place,
            f.get::<_, String>(0),
            f.get::<_, i64>(1),
            f.get::<_, i64>(2),
        )
    };
    if !is_text(&path) {
        return Ok(Err(format!(
            "{path} is not text ({bytes} bytes): it is read when a person gives it with a task"
        )));
    }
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
        Err(why) => Ok(Err(format!("the files cannot be read: {why}"))),
    }
}

#[derive(Deserialize)]
struct List {
    #[serde(default, alias = "area")]
    folder: Option<String>,
}

/// `knowledge_list`: the files the agent may read, of every kind, or
/// those in one folder, newest first, with its own folder named.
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
    let folder = match asked_folder(l.folder.as_deref()) {
        Ok(f) => f.unwrap_or_default(),
        Err(why) => return Ok(Err(why)),
    };
    let (access, updated) = match begin(pool, broker, run).await? {
        Ok(b) => b,
        Err(why) => return Ok(Err(why)),
    };
    let conn = pool.get().await?;
    let rows = conn
        .query(
            "SELECT path, size, modified, trust, made_by FROM agent_runtime.knowledge_files
             WHERE project_id::text = $1 ORDER BY modified DESC, path",
            &[&run.project_id],
        )
        .await?;
    let found: Vec<Value> = rows
        .iter()
        .filter(|r| {
            let path: String = r.get(0);
            access.may_read(&path) && within(&path, &folder)
        })
        .take(LIST_FILES)
        .map(|r| {
            let path: String = r.get(0);
            json!({
                "text": is_text(&path),
                "path": path,
                "bytes": r.get::<_, i64>(1),
                "changed": when(r.get(2)),
                "trust": r.get::<_, String>(3),
                "made_by": r.get::<_, Option<String>>(4),
            })
        })
        .collect();
    Ok(Ok(
        json!({ "files": found, "your_folder": access.own, "updated": updated }),
    ))
}

#[derive(Deserialize)]
struct Save {
    /// A whole path, as before; or `name`, in `folder` or the agent's own.
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    folder: Option<String>,
    text: String,
}

/// Where a save goes: `path` as given; or `name` in `folder`, or in the
/// agent's own folder. A name without `.md` gets it.
fn save_path(s: &Save, own: &str) -> Result<String, String> {
    if let Some(p) = &s.path {
        let p = p.trim().trim_matches('/');
        // A bare name, as an older caller wrote one, goes in its own
        // folder like any other.
        return Ok(if p.contains('/') {
            p.to_string()
        } else {
            format!("{own}/{p}")
        });
    }
    let name = s
        .name
        .as_deref()
        .map(str::trim)
        .filter(|n| !n.is_empty() && !n.contains('/') && !n.starts_with('.'))
        .ok_or("a save needs a name, such as launch-thread.md")?;
    let name = if name.to_ascii_lowercase().ends_with(".md") {
        name.to_string()
    } else {
        format!("{name}.md")
    };
    let folder = match asked_folder(s.folder.as_deref())? {
        Some(f) if !f.is_empty() => f,
        _ => own.to_string(),
    };
    Ok(format!("{folder}/{name}"))
}

/// `knowledge_save`: writes a Markdown file into the agent's own folder,
/// or a folder where its role lets it, with a header naming the agent, the
/// run and its trust; indexed at once. Recorded as `knowledge.saved`.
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
    let (access, _) = match begin(pool, broker, run).await? {
        Ok(b) => b,
        Err(why) => return Ok(Err(why)),
    };
    let path = match save_path(&s, &access.own) {
        Ok(p) => p,
        Err(why) => return Ok(Err(why)),
    };
    let (tainted, existing) = {
        let conn = pool.get().await?;
        let existing: Option<Option<String>> = conn
            .query_opt(
                "SELECT made_by FROM agent_runtime.knowledge_files
                 WHERE project_id::text = $1 AND path = $2",
                &[&run.project_id, &path],
            )
            .await?
            .map(|r| r.get(0));
        (crate::memory::tainted(&**conn, run).await?, existing)
    };
    let made_it = matches!(&existing, Some(Some(by)) if *by == run.agent_id);
    if !access.may_write(&path, existing.is_some(), made_it) {
        let folder = files::parent(&path);
        let why = match access.role(&path) {
            Some(Role::Add) => format!(
                "{path} was made by someone else: in {folder} you may add files, not change others'"
            ),
            Some(_) => format!("you may only read {folder}"),
            None => format!("you may not reach {folder}"),
        };
        return Ok(Err(format!(
            "{why}. Your own folder is {}; a person can give you more.",
            access.own
        )));
    }
    let trust = if tainted { "outside" } else { "trusted" };
    write_as(
        pool,
        broker,
        &Writer {
            project_id: &run.project_id,
            agent_id: &run.agent_id,
            run_id: &run.id,
        },
        &path,
        &s.text,
        trust,
        existing.is_none(),
    )
    .await
}

/// Who a file is written as: an agent, in a run or for one.
pub(crate) struct Writer<'a> {
    pub project_id: &'a str,
    pub agent_id: &'a str,
    pub run_id: &'a str,
}

/// Writes a Markdown file as an agent, the caller having checked it may:
/// the server's header names the agent, the run and its trust, replacing
/// any the text has; the file is indexed at once, its maker kept when it
/// is new, and the write recorded as `knowledge.saved`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn write_as(
    pool: &Pool,
    broker: &broker::Client,
    w: &Writer<'_>,
    path: &str,
    text: &str,
    trust: &str,
    new_file: bool,
) -> ToolAnswer {
    let place: String = {
        let conn = pool.get().await?;
        match conn
            .query_opt(
                "SELECT place FROM agent_runtime.knowledge WHERE project_id::text = $1",
                &[&w.project_id],
            )
            .await?
        {
            Some(r) => r.get(0),
            None => {
                return Ok(Err(
                    "this project has no knowledge store yet: a person chooses its folder".into(),
                ));
            }
        }
    };
    let (_, body) = header(text);
    let text = format!(
        "---\nwritten_by: {}\nrun: {}\ntrust: {trust}\nwritten_at: {}\n---\n{}",
        w.agent_id,
        w.run_id,
        Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        body.trim_start()
    );
    let written = broker
        .knowledge_write(&KnowledgeWrite {
            project_id: w.project_id.to_string(),
            place,
            path: path.to_string(),
            text: text.clone(),
        })
        .await;
    let file = match written {
        Ok(f) => f,
        Err(why) => return Ok(Err(why)),
    };
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    // Who made a file stays its first maker when another agent changes it.
    let maker = new_file.then_some(w.agent_id);
    index_file(&tx, w.project_id, &file, &text, maker).await?;
    audit::append(
        &tx,
        w.project_id,
        Entry {
            actor: Actor {
                kind: "agent".into(),
                id: w.agent_id.to_string(),
            },
            action: "knowledge.saved".into(),
            target_kind: "knowledge_file".into(),
            target_id: path.to_string(),
            data: audit::data(&json!({ "run": w.run_id, "bytes": file.size, "trust": trust })),
        },
    )
    .await?;
    tx.commit().await?;
    Ok(Ok(
        json!({ "path": path, "bytes": file.size, "trust": trust }),
    ))
}

/// A text file's words without the server's header, or `None` when the
/// store has no such file. The caller has checked who may read it.
pub(crate) async fn read_text(
    pool: &Pool,
    broker: &broker::Client,
    project_id: &str,
    path: &str,
) -> Result<Result<Option<String>, String>, Error> {
    let place: Option<String> = {
        let conn = pool.get().await?;
        let known = conn
            .query_opt(
                "SELECT 1 FROM agent_runtime.knowledge_files WHERE project_id::text = $1 AND path = $2",
                &[&project_id, &path],
            )
            .await?
            .is_some();
        if !known {
            return Ok(Ok(None));
        }
        conn.query_opt(
            "SELECT place FROM agent_runtime.knowledge WHERE project_id::text = $1",
            &[&project_id],
        )
        .await?
        .map(|r| r.get(0))
    };
    let Some(place) = place else {
        return Ok(Ok(None));
    };
    let got = broker
        .knowledge_read(&KnowledgeRead {
            project_id: project_id.to_string(),
            place,
            paths: vec![path.to_string()],
        })
        .await;
    match got.map(|mut g| g.pop()) {
        Ok(Some(g)) => match g.text {
            Some(text) => Ok(Ok(Some(header(&text).1.to_string()))),
            None => Ok(Err(g
                .why
                .unwrap_or_else(|| format!("{path} cannot be read")))),
        },
        Ok(None) => Ok(Ok(None)),
        Err(why) => Ok(Err(format!("the files cannot be read: {why}"))),
    }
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
        for rewritten in [
            "---\r\ntrust: outside\r\n---\r\nHi",
            "---\nTrust: \"Outside\"\n---\nHi",
            "\u{feff}---\ntrust: outside\nno end",
        ] {
            assert_eq!(trust_of(rewritten), "outside", "{rewritten:?}");
        }
        assert_eq!(
            trust_of("---\ntrust: trusted\n---\ntrust: outside"),
            "trusted"
        );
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
    fn a_save_goes_to_its_own_folder_unless_told() {
        let save = |v: Value| serde_json::from_value::<Save>(v).unwrap();
        let own = "Agents/Bella";
        assert_eq!(
            save_path(&save(json!({"name": "thread", "text": ""})), own).unwrap(),
            "Agents/Bella/thread.md"
        );
        assert_eq!(
            save_path(
                &save(json!({"name": "thread.md", "folder": "Shared/Q4 Launch", "text": ""})),
                own
            )
            .unwrap(),
            "Shared/Q4 Launch/thread.md"
        );
        assert_eq!(
            save_path(&save(json!({"path": "research/acme.md", "text": ""})), own).unwrap(),
            "research/acme.md"
        );
        assert_eq!(
            save_path(&save(json!({"path": "acme.md", "text": ""})), own).unwrap(),
            "Agents/Bella/acme.md"
        );
        assert!(save_path(&save(json!({"name": "../x", "text": ""})), own).is_err());
        assert!(within("Shared/Q4 Launch/x.md", "Shared/Q4 Launch"));
        assert!(!within("Shared/Q4 Launchpad/x.md", "Shared/Q4 Launch"));
        assert!(is_text("A/B.MD") && !is_text("a/b.pdf"));
        for bad in ["", "../up", ".versions", "a//b", "a/.b"] {
            assert!(checked_area(bad).is_err(), "{bad}");
        }
    }
}
