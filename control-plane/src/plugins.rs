//! A project's plugins (RFC 0053): packages of skills, and of the MCP
//! servers their tools come from, published as Tuff packs. An application
//! asks for a **plan**, what installing a plugin would add, read from its
//! source and never applied; a person reads it in the application; and
//! the application **applies** that exact plan, named by its fingerprint.
//!
//! Tuff's library does the packaging work: it builds the pack for the
//! open-agents layout, plans the install into the project's workspace,
//! and applies a plan only when its fingerprint is the one approved. The
//! workspace is a folder of the server's, `<plugins>/<project>/`, never the
//! project's files. Applied, each of the plugin's skills is saved to the
//! skill library ([`crate::skill_library`]) as one change, and the plugin
//! is recorded with Tuff's lock file.
//!
//! A source is an archive, a `.tar.gz` at an exact version, checked
//! against the fingerprint the application recorded when it checked the
//! plugin: the SHA-256 over the files a plan reads, so a download that
//! changed since is refused.

use std::path::{Path, PathBuf};

use deadpool_postgres::Pool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio_postgres::{GenericClient, Transaction};
use tuff_core::lockfile::{PackArtifactSource, PackSource};
use tuff_packs::build::build_for_targets;
use tuff_packs::install::{Approval, Plan as TuffPlan, apply_approved, plan_install};
use tuff_packs::workspace::{Baselines, Workspace};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::download;
use crate::skill_library::{self, NewFile, Save};
use crate::skills::{SKILL_FILE, name_ok};

/// The layout Tuff installs packs in: skills in `.agents/skills/<id>/`.
pub const TARGET: &str = "open-agents";

/// At most this many skills picked from one repository.
pub const MAX_PATHS: usize = 50;

/// Where a project's plugins are kept, and what may be fetched.
#[derive(Clone, Debug)]
pub struct Home {
    /// The folder each project's Tuff workspace is in, by project id.
    pub dir: PathBuf,
    /// Whether an archive may come over plain HTTP from this machine, as
    /// tests serve one; never set by `serve`.
    pub allow_local: bool,
}

impl Home {
    /// A folder of its own in the system's temporary directory, for tests
    /// and for a server given no folder.
    pub fn temporary() -> Home {
        Home {
            dir: std::env::temp_dir().join(format!("fella-plugins-{}", std::process::id())),
            allow_local: false,
        }
    }

    fn workspace(&self, project_id: &str) -> PathBuf {
        self.dir.join(project_id)
    }
}

/// An archive a plugin comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    /// A `.tar.gz` over HTTPS, its files in one folder.
    pub url: String,
    /// `sha256:` over the files the plan reads ([`fingerprint_of`]).
    pub fingerprint: String,
    /// Folders of skills to pick from a repository that holds many, such
    /// as `skills/internal-comms`; none when the archive is a pack.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// The release, three numbers, for a pack the server writes from
    /// `paths`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// A line saying what it is for, for a pack written from `paths`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
}

/// Where a plugin comes from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Source {
    Archive(Archive),
    Git {
        url: String,
        #[serde(rename = "ref")]
        git_ref: String,
    },
}

/// What a plan is for.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Install,
    Update,
    Remove,
}

impl Op {
    fn word(self) -> &'static str {
        match self {
            Op::Install => "install",
            Op::Update => "update",
            Op::Remove => "remove",
        }
    }
}

/// An application's request for a plan.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlanRequest {
    pub source: Option<Source>,
    pub op: Op,
    /// The plugin's name: the pack's own last part unless given; needed
    /// for a pack written from `paths`.
    pub name: Option<String>,
    /// The application's word that it checked this plugin at this
    /// fingerprint.
    #[serde(default)]
    pub trusted: bool,
}

/// What a plan does to one skill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlannedSkill {
    pub name: String,
    /// `new`, `changed` or `removed`.
    pub change: String,
    /// How many of its files the plan writes or removes.
    pub files: usize,
}

/// What a plan does to one MCP server of the plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlannedServer {
    pub name: String,
    pub change: String,
}

/// What a plan would do, as it is kept and answered.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Made {
    pub fingerprint: String,
    pub op: Op,
    pub name: String,
    pub pack: String,
    pub version: String,
    pub from_version: Option<String>,
    pub trusted: bool,
    pub skills: Vec<PlannedSkill>,
    pub mcp_servers: Vec<PlannedServer>,
    pub notes: Vec<String>,
}

/// A plan as the API answers it.
#[derive(Clone, Debug, Serialize)]
pub struct PlanOut {
    pub id: String,
    #[serde(flatten)]
    pub made: Made,
    #[serde(serialize_with = "crate::time::serialize")]
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

/// An installed plugin.
#[derive(Clone, Debug, Serialize)]
pub struct Plugin {
    pub name: String,
    pub pack: String,
    pub version: String,
    pub source: Value,
    pub fingerprint: String,
    pub trusted: bool,
    pub skills: Vec<String>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub installed_at: chrono::DateTime<chrono::Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// What applying did.
pub enum Applied {
    Installed(Plugin),
    /// The plan made again is not the one shown: nothing was written, and
    /// this one replaces it, to show and ask again.
    Changed(PlanOut),
    /// The plan was applied or replaced already, or expired.
    Gone(String),
}

/// One plan or apply at a time, since each reads and writes a workspace
/// Tuff keeps in files.
static WORKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// What a library skill of a plugin says it came from.
pub fn skill_source(plugin: &str, version: &str) -> String {
    format!("plugin:{plugin}@{version}")
}

/// The problems with a plan's request, each a sentence.
pub fn problems(req: &PlanRequest, allow_local: bool) -> Vec<String> {
    let mut out = Vec::new();
    if req.op != Op::Install {
        out.push("only install plans are made for now".into());
    }
    if let Some(n) = &req.name
        && !name_ok(n)
    {
        out.push(format!(
            "{n:?} is not a plugin's name: a-z, 0-9 and single hyphens, such as ticket-replies"
        ));
    }
    match &req.source {
        None => out.push("an install names its source".into()),
        Some(Source::Git { .. }) => {
            out.push("a git source is not taken yet: give an archive".into())
        }
        Some(Source::Archive(a)) => {
            if let Some(p) = download::address_problem(&a.url, allow_local) {
                out.push(p);
            }
            let hex = a.fingerprint.strip_prefix("sha256:").unwrap_or("");
            if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                out.push("fingerprint is sha256: and 64 hexadecimal digits".into());
            }
            if a.paths.len() > MAX_PATHS {
                out.push(format!("at most {MAX_PATHS} paths"));
            }
            for (i, p) in a.paths.iter().enumerate() {
                let label = p.rsplit('/').next().unwrap_or("");
                if !folder_ok(p) || !name_ok(label) {
                    out.push(format!(
                        "{p:?} is not a skill's folder: relative, parts joined by /, ending in the skill's name"
                    ));
                } else if a.paths[..i]
                    .iter()
                    .any(|q| q.rsplit('/').next() == Some(label))
                {
                    out.push(format!("two paths end in {label}"));
                }
            }
            if a.paths.is_empty() {
                if a.version.is_some() || a.about.is_some() {
                    out.push("version and about are for a pack written from paths".into());
                }
            } else {
                if req.name.is_none() {
                    out.push("a plugin picked from paths is given a name".into());
                }
                if !a.version.as_deref().is_some_and(semver) {
                    out.push("a plugin picked from paths is given a version of three numbers, such as 1.0.0".into());
                }
                if a.about.as_ref().is_some_and(|s| s.chars().count() > 300) {
                    out.push("about is at most 300 characters".into());
                }
            }
        }
    }
    if req.trusted && !matches!(req.source, Some(Source::Archive(_))) {
        out.push("only a plugin from an archive, with its fingerprint, may be trusted".into());
    }
    out
}

fn folder_ok(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 255
        && !p.contains('\\')
        && p.split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
}

fn semver(v: &str) -> bool {
    let parts: Vec<&str> = v.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|p| !p.is_empty() && p.len() <= 9 && p.bytes().all(|b| b.is_ascii_digit()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The fingerprint of what a plan reads from an unpacked archive at
/// `root`, as `sha256:<hex>`. With `paths`, each folder's files, the
/// folders by their last part and the files by path inside, a line
/// `<last part>/<path>` then a line of the file's SHA-256; without, every
/// file of the archive, a line `<path>` then its SHA-256. Hidden files
/// and folders are left out.
pub fn fingerprint_of(root: &Path, paths: &[String]) -> Result<String, Error> {
    let mut all = Sha256::new();
    if paths.is_empty() {
        for (inside, bytes) in files_of(root)? {
            all.update(format!("{inside}\n{}\n", hex(&Sha256::digest(&bytes))));
        }
    } else {
        let mut sorted: Vec<(&str, &String)> = paths
            .iter()
            .map(|p| (p.rsplit('/').next().unwrap_or(p), p))
            .collect();
        sorted.sort();
        for (label, path) in sorted {
            let folder = root.join(path);
            if !folder.join(SKILL_FILE).is_file() {
                return Err(Error::Invalid(format!(
                    "the archive has no {SKILL_FILE} at {path}"
                )));
            }
            for (inside, bytes) in files_of(&folder)? {
                all.update(format!(
                    "{label}/{inside}\n{}\n",
                    hex(&Sha256::digest(&bytes))
                ));
            }
        }
    }
    Ok(format!("sha256:{}", hex(&all.finalize())))
}

/// Every file of a folder, by path inside it with `/`, sorted, leaving
/// out hidden files and folders.
fn files_of(root: &Path) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let read =
        |p: &Path, e: std::io::Error| Error::Invalid(format!("reading {}: {e}", p.display()));
    let mut out = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for e in std::fs::read_dir(&folder).map_err(|e| read(&folder, e))? {
            let e = e.map_err(|e| read(&folder, e))?;
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let path = e.path();
            let kind = e.file_type().map_err(|e| read(&path, e))?;
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let inside = path
                    .strip_prefix(root)
                    .map_err(|_| Error::Invalid(format!("{} is outside", path.display())))?
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                let bytes = std::fs::read(&path).map_err(|e| read(&path, e))?;
                out.push((inside, bytes));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// A folder in the system's temporary directory, removed when dropped.
struct TempFolder(PathBuf);

impl TempFolder {
    fn new() -> Result<TempFolder, Error> {
        static MADE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let path =
            std::env::temp_dir().join(format!("fella-plugin-{}-{nanos}-{n}", std::process::id()));
        std::fs::create_dir_all(&path)
            .map_err(|e| Error::Invalid(format!("making {}: {e}", path.display())))?;
        Ok(TempFolder(path))
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A TOML basic string, for the pack the server writes.
fn toml_string(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' | '\r' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The `description:` of a SKILL.md's front matter, when it has one.
fn description_of(skill_md: &str) -> Option<String> {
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

fn writing(e: std::io::Error) -> Error {
    Error::Invalid(format!("writing the pack: {e}"))
}

/// Unpacks a downloaded archive, checks its fingerprint, and answers the
/// pack to plan: the archive itself, or a pack written from its `paths`
/// and named `plugin/<name>`. The folder holds both until dropped.
fn unpack(bytes: &[u8], a: &Archive, name: Option<&str>) -> Result<(TempFolder, PathBuf), Error> {
    let tmp = TempFolder::new()?;
    let source = tmp.0.join("source");
    download::unpack_tar_gz(bytes, &source)?;
    if fingerprint_of(&source, &a.paths)? != a.fingerprint {
        return Err(Error::Invalid(
            "the archive downloaded is not the one checked: its fingerprint differs".into(),
        ));
    }
    if a.paths.is_empty() {
        return Ok((tmp, source));
    }
    let name = name.unwrap_or_default();
    let version = a.version.clone().unwrap_or_default();
    let pack = tmp.0.join("pack");
    let mut manifest = format!(
        "schema = 1\nname = {}\nversion = {}\ndescription = {}\n\n[build]\ntargets = [\"{TARGET}\"]\n",
        toml_string(&format!("plugin/{name}")),
        toml_string(&version),
        toml_string(a.about.as_deref().unwrap_or(name)),
    );
    for path in &a.paths {
        let id = path.rsplit('/').next().unwrap_or(path);
        manifest.push_str(&format!(
            "\n[[capabilities]]\npath = {}\n",
            toml_string(&format!("capabilities/{id}"))
        ));
        let into = pack.join("capabilities").join(id);
        let files = files_of(&source.join(path))?;
        for (inside, data) in &files {
            let target = into.join(inside);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(writing)?;
            }
            std::fs::write(&target, data).map_err(writing)?;
        }
        let about = files
            .iter()
            .find(|(p, _)| p == SKILL_FILE)
            .and_then(|(_, b)| description_of(&String::from_utf8_lossy(b)))
            .unwrap_or_else(|| id.to_string());
        let listed: Vec<String> = files.iter().map(|(p, _)| toml_string(p)).collect();
        std::fs::write(
            into.join("tuff.toml"),
            format!(
                "id = {}\nversion = {}\ntype = \"skill\"\ndescription = {}\nfiles = [{}]\n",
                toml_string(id),
                toml_string(&version),
                toml_string(&about),
                listed.join(", ")
            ),
        )
        .map_err(writing)?;
    }
    std::fs::write(pack.join("tuff-pack.toml"), manifest).map_err(writing)?;
    Ok((tmp, pack))
}

fn tuff_error(e: tuff_packs::TuffError) -> Error {
    Error::Invalid(format!("tuff: {e}"))
}

/// A value Tuff serialises as one word, such as `skill` or `add`.
fn word(value: &impl Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default()
}

/// What a plan calls a member's change.
fn change_word(change: &impl Serialize) -> String {
    match word(change).as_str() {
        "add" => "new".into(),
        "update" => "changed".into(),
        "remove" => "removed".into(),
        other => other.into(),
    }
}

/// Plans installing the pack at `pack_root` into the workspace at `dir`.
fn tuff_plan(
    dir: &Path,
    pack_root: &Path,
    name: Option<&str>,
    trusted: bool,
) -> Result<(Made, TuffPlan), Error> {
    std::fs::create_dir_all(dir)
        .map_err(|e| Error::Invalid(format!("making {}: {e}", dir.display())))?;
    let workspace = Workspace::init(dir).map_err(tuff_error)?;
    let targets = [TARGET.to_string()];
    let built = build_for_targets(pack_root, &targets).map_err(tuff_error)?;
    // Said in the server's words before Tuff refuses in its own: a pack
    // installed already, or a member whose id another pack holds.
    let lock = tuff_core::lockfile::require_lockfile(dir).map_err(tuff_error)?;
    let pack_name = &built.artifact.metadata.name;
    if !lock.pack_members(pack_name).is_empty() {
        return Err(Error::Exists(format!(
            "the pack {pack_name} is installed already"
        )));
    }
    let members = tuff_packs::inspect::members(&built.artifact).map_err(tuff_error)?;
    let taken: Vec<&str> = members
        .iter()
        .filter(|m| lock.capabilities.contains_key(&m.id))
        .map(|m| m.id.as_str())
        .collect();
    if !taken.is_empty() {
        return Err(Error::Exists(format!(
            "the project has skills named {} already",
            taken.join(", ")
        )));
    }
    let source = PackSource::Artifact(PackArtifactSource { registry: None });
    let plan = plan_install(&workspace, &built.artifact, &source, &targets).map_err(tuff_error)?;
    let meta = &built.artifact.metadata;
    let name = match name {
        Some(n) => n.to_string(),
        None => {
            let last = meta.name.rsplit('/').next().unwrap_or(&meta.name);
            if !name_ok(last) {
                return Err(Error::Invalid(format!(
                    "the pack {} has no name a plugin may take: give one",
                    meta.name
                )));
            }
            last.to_string()
        }
    };
    let mut skills = Vec::new();
    let mut mcp_servers = Vec::new();
    let mut notes: Vec<String> = built.notes.clone();
    for m in &plan.members {
        match word(&m.capability_type).as_str() {
            "skill" => {
                if !name_ok(&m.id) {
                    return Err(Error::Invalid(format!(
                        "the skill {:?} has no name a skill may take",
                        m.id
                    )));
                }
                let under = format!(".agents/skills/{}/", m.id);
                skills.push(PlannedSkill {
                    name: m.id.clone(),
                    change: change_word(&m.change),
                    files: plan
                        .files
                        .iter()
                        .filter(|f| f.path.starts_with(&under))
                        .count(),
                });
            }
            "mcp-server" => mcp_servers.push(PlannedServer {
                name: m.id.clone(),
                change: change_word(&m.change),
            }),
            kind => notes.push(format!(
                "{} is a {kind}, which this server does not use",
                m.id
            )),
        }
    }
    notes.extend(plan.notes.iter().cloned());
    let made = Made {
        fingerprint: plan.fingerprint.clone(),
        op: Op::Install,
        name,
        pack: meta.name.clone(),
        version: meta.version.clone(),
        from_version: plan.installed.as_ref().map(|r| r.version.clone()),
        trusted,
        skills,
        mcp_servers,
        notes,
    };
    Ok((made, plan))
}

/// Runs `work` on a blocking thread, as Tuff's calls write files.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| Error::Invalid(format!("the plugin's work stopped: {e}")))?
}

/// Refuses a plan whose plugin or skills take names the project uses: a
/// plugin of that name, or a library skill that is not this plugin's.
async fn check_free<C: GenericClient>(c: &C, project_id: &str, made: &Made) -> Result<(), Error> {
    if c.query_opt(
        "SELECT 1 FROM agent_runtime.plugins WHERE project_id::text = $1 AND name = $2",
        &[&project_id, &made.name],
    )
    .await?
    .is_some()
    {
        return Err(Error::Exists(format!(
            "the plugin {} is installed already",
            made.name
        )));
    }
    let ours = format!("plugin:{}@", made.name);
    let library = skill_library::list(c, project_id).await?;
    let taken: Vec<&str> = made
        .skills
        .iter()
        .filter(|s| s.change != "removed")
        .filter(|s| {
            library.iter().any(|l| {
                l.name == s.name && !l.source.as_deref().is_some_and(|x| x.starts_with(&ours))
            })
        })
        .map(|s| s.name.as_str())
        .collect();
    if !taken.is_empty() {
        return Err(Error::Exists(format!(
            "the project has skills named {} already",
            taken.join(", ")
        )));
    }
    Ok(())
}

/// Keeps a plan for an hour and records it.
async fn keep(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    source: &Source,
    made: Made,
) -> Result<PlanOut, Error> {
    let row = tx
        .query_one(
            "INSERT INTO agent_runtime.plugin_plans
                 (project_id, op, name, source, trusted, fingerprint, answer, expires_at)
             VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, now() + interval '1 hour')
             RETURNING id::text, expires_at",
            &[
                &project_id,
                &made.op.word(),
                &made.name,
                &serde_json::to_value(source).unwrap_or_default(),
                &made.trusted,
                &made.fingerprint,
                &serde_json::to_value(&made).unwrap_or_default(),
            ],
        )
        .await?;
    let id: String = row.get(0);
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "plugin.planned".into(),
            target_kind: "plugin".into(),
            target_id: made.name.clone(),
            data: audit::data(&json!({
                "plan": id,
                "op": made.op,
                "fingerprint": made.fingerprint,
                "version": made.version,
                "source": source,
            })),
        },
    )
    .await?;
    Ok(PlanOut {
        id,
        made,
        expires_at: row.get(1),
    })
}

/// Downloads a request's archive. Only archives are planned for now, as
/// [`problems`] says.
async fn archive_of<'a>(
    http: &reqwest::Client,
    source: &'a Source,
) -> Result<(&'a Archive, Vec<u8>), Error> {
    let Source::Archive(a) = source else {
        return Err(Error::Invalid(
            "a git source is not taken yet: give an archive".into(),
        ));
    };
    let bytes = download::fetch(http, &a.url, download::MAX_DOWNLOAD).await?;
    Ok((a, bytes))
}

/// Makes a plan for an application and keeps it: what installing the
/// plugin would add, nothing written but the workspace's empty lock.
pub async fn plan(
    pool: &Pool,
    home: &Home,
    http: &reqwest::Client,
    actor: &Actor,
    project_id: &str,
    req: PlanRequest,
) -> Result<PlanOut, Error> {
    let problems = problems(&req, home.allow_local);
    if !problems.is_empty() {
        return Err(Error::Invalid(problems.join("; ")));
    }
    let source = req.source.clone().unwrap_or(Source::Git {
        url: String::new(),
        git_ref: String::new(),
    });
    let (archive, bytes) = archive_of(http, &source).await?;
    let _one = WORKING.lock().await;
    let (dir, a, name, trusted) = (
        home.workspace(project_id),
        archive.clone(),
        req.name.clone(),
        req.trusted,
    );
    let made = blocking(move || {
        let (_tmp, pack) = unpack(&bytes, &a, name.as_deref())?;
        tuff_plan(&dir, &pack, name.as_deref(), trusted).map(|(made, _)| made)
    })
    .await?;
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    check_free(&*tx, project_id, &made).await?;
    let out = keep(&tx, actor, project_id, &source, made).await?;
    tx.commit().await?;
    Ok(out)
}

/// A copy of a workspace taken before Tuff writes to it, put back when the
/// database refuses what was installed, so the two never disagree.
struct Backup {
    dir: PathBuf,
    copy: PathBuf,
}

impl Backup {
    fn take(dir: &Path) -> Result<Backup, Error> {
        let copy = dir.with_extension("before");
        let _ = std::fs::remove_dir_all(&copy);
        copy_dir(dir, &copy)?;
        Ok(Backup {
            dir: dir.to_path_buf(),
            copy,
        })
    }

    fn restore(self) -> Result<(), Error> {
        let _ = std::fs::remove_dir_all(&self.dir);
        std::fs::rename(&self.copy, &self.dir)
            .map_err(|e| Error::Invalid(format!("putting the plugins' folder back: {e}")))
    }

    fn drop_copy(self) {
        let _ = std::fs::remove_dir_all(&self.copy);
    }
}

fn copy_dir(from: &Path, to: &Path) -> Result<(), Error> {
    let io = |e: std::io::Error| Error::Invalid(format!("copying the plugins' folder: {e}"));
    std::fs::create_dir_all(to).map_err(io)?;
    for e in std::fs::read_dir(from).map_err(io)? {
        let e = e.map_err(io)?;
        let kind = e.file_type().map_err(io)?;
        let target = to.join(e.file_name());
        if kind.is_dir() {
            copy_dir(&e.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(e.path(), &target).map_err(io)?;
        }
    }
    Ok(())
}

/// A skill read from the workspace: its name and its files, by path.
type SkillFiles = (String, Vec<(String, Vec<u8>)>);

/// What the blocking part of applying did.
enum Wrote {
    Done {
        backup: Backup,
        skills: Vec<SkillFiles>,
        lock: String,
    },
    Changed(Made),
}

/// Applies a kept plan when it is still the change shown: the source is
/// planned again, and Tuff applies the new plan only when its fingerprint
/// is `fingerprint`. Installed, the plugin's skills are saved to the
/// library and the plugin recorded, in one transaction; if that fails,
/// the workspace is put back as it was.
pub async fn apply(
    pool: &Pool,
    home: &Home,
    http: &reqwest::Client,
    actor: &Actor,
    project_id: &str,
    plan_id: &str,
    fingerprint: &str,
) -> Result<Applied, Error> {
    let conn = pool.get().await?;
    let row = conn
        .query_opt(
            "SELECT source, answer, ended, expires_at < now() FROM agent_runtime.plugin_plans
             WHERE id::text = $1 AND project_id::text = $2",
            &[&plan_id, &project_id],
        )
        .await?
        .ok_or_else(|| Error::NotFound(format!("the plan {plan_id}")))?;
    drop(conn);
    if let Some(ended) = row.get::<_, Option<String>>(2) {
        return Ok(Applied::Gone(format!(
            "the plan {plan_id} was {ended} already"
        )));
    }
    if row.get::<_, bool>(3) {
        return Ok(Applied::Gone(format!(
            "the plan {plan_id} expired: ask for a new one"
        )));
    }
    let source: Source = serde_json::from_value(row.get(0))
        .map_err(|e| Error::Invalid(format!("the plan's source: {e}")))?;
    let shown: Made =
        serde_json::from_value(row.get(1)).map_err(|e| Error::Invalid(format!("the plan: {e}")))?;
    if fingerprint != shown.fingerprint {
        return Err(Error::Invalid(format!(
            "{fingerprint} is not the fingerprint of the plan {plan_id}"
        )));
    }
    let (archive, bytes) = archive_of(http, &source).await?;
    let _one = WORKING.lock().await;
    let dir = home.workspace(project_id);
    let (a, name, trusted, approved) = (
        archive.clone(),
        shown.name.clone(),
        shown.trusted,
        fingerprint.to_string(),
    );
    let picked = !archive.paths.is_empty();
    let wrote = blocking(move || {
        let (_tmp, pack) = unpack(&bytes, &a, picked.then_some(name.as_str()))?;
        let (made, tuff) = tuff_plan(&dir, &pack, Some(&name), trusted)?;
        if made.fingerprint != approved {
            return Ok(Wrote::Changed(made));
        }
        let backup = Backup::take(&dir)?;
        let workspace = Workspace::open(&dir).map_err(tuff_error)?;
        match apply_approved(&workspace, &Baselines::in_workspace(), tuff, &approved) {
            Ok(Approval::Applied(_)) => {}
            Ok(Approval::Changed(_)) => {
                backup.drop_copy();
                return Ok(Wrote::Changed(made));
            }
            Err(e) => {
                backup.restore()?;
                return Err(tuff_error(e));
            }
        }
        let read = || -> Result<_, Error> {
            let mut skills = Vec::new();
            for s in made.skills.iter().filter(|s| s.change != "removed") {
                let files = files_of(&dir.join(".agents/skills").join(&s.name))?;
                skills.push((s.name.clone(), files));
            }
            let lock = std::fs::read_to_string(dir.join("tuff.lock"))
                .map_err(|e| Error::Invalid(format!("reading tuff.lock: {e}")))?;
            Ok((skills, lock))
        };
        match read() {
            Ok((skills, lock)) => Ok(Wrote::Done {
                backup,
                skills,
                lock,
            }),
            Err(e) => {
                backup.restore()?;
                Err(e)
            }
        }
    })
    .await?;
    let mut conn = pool.get().await?;
    match wrote {
        Wrote::Changed(made) => {
            let tx = conn.transaction().await?;
            end_plan(&tx, plan_id, "replaced").await?;
            let out = keep(&tx, actor, project_id, &source, made).await?;
            tx.commit().await?;
            Ok(Applied::Changed(out))
        }
        Wrote::Done {
            backup,
            skills,
            lock,
        } => {
            let recorded = async {
                let tx = conn.transaction().await?;
                let plugin = record(
                    &tx, actor, project_id, plan_id, &source, &shown, skills, &lock,
                )
                .await?;
                tx.commit().await?;
                Ok::<_, Error>(plugin)
            }
            .await;
            match recorded {
                Ok(plugin) => {
                    backup.drop_copy();
                    Ok(Applied::Installed(plugin))
                }
                Err(e) => {
                    blocking(move || backup.restore()).await?;
                    Err(e)
                }
            }
        }
    }
}

async fn end_plan(tx: &Transaction<'_>, plan_id: &str, how: &str) -> Result<(), Error> {
    tx.execute(
        "UPDATE agent_runtime.plugin_plans SET ended = $2, ended_at = now()
         WHERE id::text = $1 AND ended IS NULL",
        &[&plan_id, &how],
    )
    .await?;
    Ok(())
}

/// Saves an installed plugin's skills to the library and records it.
#[allow(clippy::too_many_arguments)]
async fn record(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    plan_id: &str,
    source: &Source,
    made: &Made,
    skills: Vec<SkillFiles>,
    lock: &str,
) -> Result<Plugin, Error> {
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('plugin ' || $1 || ' ' || $2))",
        &[&project_id, &made.name],
    )
    .await?;
    check_free(tx, project_id, made).await?;
    let from = skill_source(&made.name, &made.version);
    let mut names = Vec::new();
    for (name, files) in skills {
        let files = files
            .into_iter()
            .map(|(path, bytes)| NewFile { path, bytes })
            .collect();
        skill_library::save(
            tx,
            actor,
            project_id,
            &name,
            Save {
                files,
                source: Some(from.clone()),
                expect_version: None,
            },
        )
        .await?;
        names.push(name);
    }
    let Source::Archive(archive) = source else {
        return Err(Error::Invalid("only archives are installed for now".into()));
    };
    tx.execute(
        "INSERT INTO agent_runtime.plugins
             (project_id, name, pack, version, source, fingerprint, trusted, skills, lock)
         VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9)",
        &[
            &project_id,
            &made.name,
            &made.pack,
            &made.version,
            &serde_json::to_value(source).unwrap_or_default(),
            &archive.fingerprint,
            &made.trusted,
            &names,
            &lock,
        ],
    )
    .await?;
    end_plan(tx, plan_id, "applied").await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "plugin.installed".into(),
            target_kind: "plugin".into(),
            target_id: made.name.clone(),
            data: audit::data(&json!({
                "plan": plan_id,
                "version": made.version,
                "source": source,
                "fingerprint": archive.fingerprint,
                "trusted": made.trusted,
                "skills": names,
            })),
        },
    )
    .await?;
    get(tx, project_id, &made.name).await
}

const COLUMNS: &str =
    "name, pack, version, source, fingerprint, trusted, skills, installed_at, updated_at";

fn plugin_of(r: &tokio_postgres::Row) -> Plugin {
    Plugin {
        name: r.get(0),
        pack: r.get(1),
        version: r.get(2),
        source: r.get(3),
        fingerprint: r.get(4),
        trusted: r.get(5),
        skills: r.get(6),
        installed_at: r.get(7),
        updated_at: r.get(8),
    }
}

/// An installed plugin.
pub async fn get<C: GenericClient>(c: &C, project_id: &str, name: &str) -> Result<Plugin, Error> {
    c.query_opt(
        &format!(
            "SELECT {COLUMNS} FROM agent_runtime.plugins WHERE project_id::text = $1 AND name = $2"
        ),
        &[&project_id, &name],
    )
    .await?
    .map(|r| plugin_of(&r))
    .ok_or_else(|| Error::NotFound(format!("the plugin {name}")))
}

/// The project's installed plugins, by name.
pub async fn list<C: GenericClient>(c: &C, project_id: &str) -> Result<Vec<Plugin>, Error> {
    Ok(c.query(
        &format!(
            "SELECT {COLUMNS} FROM agent_runtime.plugins WHERE project_id::text = $1 ORDER BY name"
        ),
        &[&project_id],
    )
    .await?
    .iter()
    .map(plugin_of)
    .collect())
}

/// The installed plugin a skill belongs to, if any: such a skill is saved
/// and removed only by its plugin, since its next update would overwrite
/// a change without anyone being told.
pub async fn owner_of<C: GenericClient>(
    c: &C,
    project_id: &str,
    skill: &str,
) -> Result<Option<String>, Error> {
    Ok(c.query_opt(
        "SELECT name FROM agent_runtime.plugins
         WHERE project_id::text = $1 AND $2 = ANY (skills) ORDER BY name LIMIT 1",
        &[&project_id, &skill],
    )
    .await?
    .map(|r| r.get(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn archive(paths: &[&str]) -> Archive {
        Archive {
            url: "https://example.com/kit.tar.gz".into(),
            fingerprint: format!("sha256:{}", "0".repeat(64)),
            paths: paths.iter().map(|p| p.to_string()).collect(),
            version: (!paths.is_empty()).then(|| "1.0.0".into()),
            about: None,
        }
    }

    fn request(source: Source, name: Option<&str>) -> PlanRequest {
        PlanRequest {
            source: Some(source),
            op: Op::Install,
            name: name.map(str::to_string),
            trusted: false,
        }
    }

    #[test]
    fn a_plan_request_is_checked() {
        let good = request(
            Source::Archive(archive(&["skills/internal-comms"])),
            Some("team-updates"),
        );
        assert!(
            problems(&good, false).is_empty(),
            "{:?}",
            problems(&good, false)
        );
        let mut bad = archive(&["../up", "skills/.hidden", "a/x", "b/x"]);
        bad.url = "http://example.com/kit.tar.gz".into();
        bad.fingerprint = "md5:1".into();
        bad.version = Some("v1".into());
        let mut req = request(Source::Archive(bad), None);
        req.op = Op::Update;
        let found = problems(&req, false).join("\n");
        for expected in [
            "only install plans",
            "not an https:// address",
            "64 hexadecimal digits",
            "\"../up\" is not a skill's folder",
            "\"skills/.hidden\" is not a skill's folder",
            "two paths end in x",
            "is given a name",
            "version of three numbers",
        ] {
            assert!(found.contains(expected), "{expected} in {found}");
        }
        let git = PlanRequest {
            trusted: true,
            ..request(
                Source::Git {
                    url: "https://example.com/kit".into(),
                    git_ref: "v1.0.0".into(),
                },
                None,
            )
        };
        let found = problems(&git, false).join("\n");
        assert!(found.contains("git source"), "{found}");
        assert!(found.contains("may be trusted"), "{found}");
    }

    #[test]
    fn a_source_reads_as_the_api_writes_it() {
        let s: Source = serde_json::from_value(json!({
            "archive": { "url": "https://example.com/a.tar.gz", "fingerprint": "sha256:00" }
        }))
        .unwrap();
        assert!(matches!(s, Source::Archive(ref a) if a.paths.is_empty()));
        let g: Source =
            serde_json::from_value(json!({ "git": { "url": "u", "ref": "v1.0.0" } })).unwrap();
        assert!(matches!(g, Source::Git { ref git_ref, .. } if git_ref == "v1.0.0"));
    }

    #[test]
    fn a_skills_description_is_read_from_its_front_matter() {
        assert_eq!(
            description_of("---\nname: a\ndescription: \"Writes well\"\n---\nBody"),
            Some("Writes well".into())
        );
        assert_eq!(description_of("No front matter"), None);
    }

    #[test]
    fn a_fingerprint_covers_the_folders_picked() {
        let root = TempFolder::new().unwrap();
        let skill = root.0.join("skills/internal-comms");
        std::fs::create_dir_all(skill.join("examples")).unwrap();
        std::fs::write(skill.join("SKILL.md"), "Hi\n").unwrap();
        std::fs::write(skill.join("examples/a.md"), "A\n").unwrap();
        std::fs::write(root.0.join("README.md"), "Elsewhere\n").unwrap();
        let picked = ["skills/internal-comms".to_string()];
        let one = fingerprint_of(&root.0, &picked).unwrap();
        std::fs::write(root.0.join("README.md"), "Changed\n").unwrap();
        assert_eq!(fingerprint_of(&root.0, &picked).unwrap(), one);
        let whole = fingerprint_of(&root.0, &[]).unwrap();
        std::fs::write(skill.join("examples/a.md"), "B\n").unwrap();
        assert_ne!(fingerprint_of(&root.0, &picked).unwrap(), one);
        assert_ne!(fingerprint_of(&root.0, &[]).unwrap(), whole);
        assert!(fingerprint_of(&root.0, &["skills".to_string()]).is_err());
    }
}
