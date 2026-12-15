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
use tuff_packs::git::{CheckoutRequest, checkout};
use tuff_packs::import::source_pack_of;
use tuff_packs::install::{
    Approval, Plan as TuffPlan, UpdateRequest, apply_approved, plan_install, plan_remove,
    plan_update,
};
use tuff_packs::workspace::{Baselines, Workspace};

use crate::Error;
use crate::audit::{self, Actor, Entry};
use crate::download;
use crate::outbound::Outbound;
use crate::skill_library::{self, NewFile, Save};
use crate::skills::{SKILL_FILE, description_of, name_ok};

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
    /// The OSV server a scan looks libraries up at (RFC 0058); `None`
    /// looks nothing up.
    pub osv: Option<String>,
}

impl Home {
    /// A folder of its own in the system's temporary directory, for tests
    /// and for a server given no folder.
    pub fn temporary() -> Home {
        Home {
            dir: std::env::temp_dir().join(format!("fella-plugins-{}", std::process::id())),
            allow_local: false,
            osv: None,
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
    /// A repository Tuff checks out with `git`, at a tag, branch or
    /// commit; the newest release tag when `ref` is absent. An update
    /// looks it up again.
    Git {
        url: String,
        #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
        git_ref: Option<String>,
        /// The folder holding the pack, when it is not at the top.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
        /// Folders of skills to take from a repository that is no pack
        /// (RFC 0054), such as `skills/release-notes`, or `.` for a skill
        /// at the top; the server writes a pack of them, as for an
        /// archive's `paths`. The repository is checked out at `ref`, or
        /// its default branch, never at a release tag it looks up.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        paths: Vec<String>,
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
    /// For an install: a skill already in the library under one of the
    /// plugin's skill names is taken over by the plugin when its files
    /// are the plugin's exactly, as when moving skills saved by hand into
    /// the plugin they came from. Without it, such a name is refused.
    #[serde(default)]
    pub take_over: bool,
}

/// What a plan does to one skill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlannedSkill {
    pub name: String,
    /// `new`, `changed` or `removed`.
    pub change: String,
    /// How many of its files the plan writes or removes.
    pub files: usize,
    /// What it is for, as the pack says; empty for a removal.
    #[serde(default)]
    pub description: String,
    /// Whether it runs code on the machine, as Tuff reads the pack.
    #[serde(default)]
    pub runs_code: bool,
}

/// What a plan does to one MCP server of the plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlannedServer {
    pub name: String,
    pub change: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub runs_code: bool,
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
    /// What the release is read from: an archive's fingerprint, or
    /// `git:<commit>` for a repository; empty for a removal.
    #[serde(default)]
    pub source_fingerprint: String,
    /// Asked with `take_over`: library skills of the same names and files
    /// become the plugin's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub take_over: bool,
    /// What a scan of the release's files found (RFC 0056); none for a
    /// removal or a change of trust alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan: Option<crate::plugin_scan::Scan>,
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
    /// Its MCP servers, each waiting for a person to add it.
    pub servers: Vec<WaitingServer>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub installed_at: chrono::DateTime<chrono::Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

/// An MCP server a plugin brought, never started or reached by
/// installing it: a person adds it as any MCP server is added, with its
/// sign-in or secrets, its tools off until kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WaitingServer {
    pub name: String,
    /// `http` for a remote server, `stdio` for a program.
    pub transport: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// A program's command and its arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command: Vec<String>,
    /// The names of a program's environment variables, its secrets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<String>,
    /// The names of a remote server's headers that carry a secret.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<String>,
    /// The MCP server a person added from it, once one did.
    pub added: Option<String>,
}

/// What asking for a plan answered.
pub enum Planned {
    Plan(PlanOut),
    /// An update to the release installed already: no plan is made.
    Unchanged(Plugin),
    /// The source is a git repository and this machine has no `git`.
    GitMissing,
}

/// What applying did.
pub enum Applied {
    Installed(Plugin),
    Updated(Plugin),
    /// The plugin's name, removed.
    Removed(String),
    /// The plan made again is not the one shown: nothing was written, and
    /// this one replaces it, to show and ask again.
    Changed(PlanOut),
    /// The plan was applied or replaced already, or expired.
    Gone(String),
    /// The source is a git repository and this machine has no `git`.
    GitMissing,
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
    match req.op {
        Op::Install => {
            if req.source.is_none() {
                out.push("an install names its source".into());
            }
        }
        Op::Update | Op::Remove => {
            if req.name.is_none() {
                out.push(format!("an {} names the plugin", req.op.word()));
            }
        }
    }
    if req.op == Op::Remove && (req.source.is_some() || req.trusted) {
        out.push("a removal takes only the plugin's name".into());
    }
    if req.take_over && req.op != Op::Install {
        out.push("take_over is for an install".into());
    }
    if let Some(n) = &req.name
        && !name_ok(n)
    {
        out.push(format!(
            "{n:?} is not a plugin's name: a-z, 0-9 and single hyphens, such as ticket-replies"
        ));
    }
    match &req.source {
        None => {}
        Some(Source::Git {
            url,
            git_ref,
            path,
            paths,
        }) => {
            let local = allow_local && (url.starts_with('/') || url.starts_with("file://"));
            let https = url.starts_with("https://") && url.len() > "https://".len();
            if url.len() > 500 || !(https || local) || url.chars().any(char::is_whitespace) {
                out.push(format!("{url} is not an https:// address of a repository"));
            }
            if let Some(r) = git_ref
                && (r.is_empty()
                    || r.len() > 200
                    || r.starts_with('-')
                    || r.chars().any(|c| c.is_whitespace() || c.is_control()))
            {
                out.push(format!("{r:?} is not a tag, branch or commit"));
            }
            if let Some(p) = path
                && !folder_ok(p)
            {
                out.push(format!("{p:?} is not a folder inside the repository"));
            }
            if !paths.is_empty() {
                if path.is_some() {
                    out.push("paths are folders from the repository's top: give no path".into());
                }
                if paths.len() > MAX_PATHS {
                    out.push(format!("at most {MAX_PATHS} paths"));
                }
                let name = req.name.as_deref().unwrap_or_default();
                if req.name.is_none() {
                    out.push("a plugin picked from paths is given a name".into());
                }
                let labels: Vec<&str> = paths.iter().map(|p| skill_id(p, name)).collect();
                for (i, p) in paths.iter().enumerate() {
                    if p != "." && (!folder_ok(p) || !name_ok(labels[i])) {
                        out.push(format!(
                            "{p:?} is not a skill's folder: . for the top, or relative, parts joined by /, ending in the skill's name"
                        ));
                    } else if labels[..i].contains(&labels[i]) {
                        out.push(format!("two paths end in {}", labels[i]));
                    }
                }
            }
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
    let checkable = match &req.source {
        Some(Source::Archive(_)) => true,
        Some(Source::Git {
            git_ref: Some(r), ..
        }) => full_commit(r),
        _ => false,
    };
    if req.trusted && req.op != Op::Remove && !checkable {
        out.push(
            "only a plugin from an archive with its fingerprint, or from a repository at a commit named in full, may be trusted"
                .into(),
        );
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
/// Every file under `root` but a repository's own `.git`, each by its
/// path from `root`, for a scan (RFC 0056): hidden files too, since what
/// a person does not see is what a scan is for.
fn every_file(root: &Path) -> Result<Vec<(String, Vec<u8>)>, Error> {
    let read =
        |p: &Path, e: std::io::Error| Error::Invalid(format!("reading {}: {e}", p.display()));
    let mut out = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for e in std::fs::read_dir(&folder).map_err(|e| read(&folder, e))? {
            let e = e.map_err(|e| read(&folder, e))?;
            if e.file_name() == ".git" {
                continue;
            }
            let path = e.path();
            let kind = e.file_type().map_err(|e| read(&path, e))?;
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file() {
                let rel = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((rel, std::fs::read(&path).map_err(|e| read(&path, e))?));
            }
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(out)
}

/// Scans an installed plugin again (RFC 0056): the files of its skills as
/// the project's workspace holds them.
pub async fn scan_installed(
    pool: &Pool,
    home: &Home,
    http: &Outbound,
    project_id: &str,
    name: &str,
) -> Result<crate::plugin_scan::Scan, Error> {
    let plugin = {
        let conn = pool.get().await?;
        get(&**conn, project_id, name).await?
    };
    let skills = home.workspace(project_id).join(".agents").join("skills");
    let mut files = Vec::new();
    for skill in &plugin.skills {
        let dir = skills.join(skill);
        if dir.is_dir() {
            for (path, bytes) in every_file(&dir)? {
                files.push((format!("{skill}/{path}"), bytes));
            }
        }
    }
    let mut scan = crate::plugin_scan::scan(&files);
    crate::plugin_libraries::look_up(http.trusted(), home.osv.as_deref(), &mut scan).await;
    Ok(scan)
}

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
    let pack = write_pack(
        &tmp.0,
        &source,
        &a.paths,
        name.unwrap_or_default(),
        a.version.as_deref().unwrap_or_default(),
        a.about.as_deref(),
    )?;
    Ok((tmp, pack))
}

/// The id of the skill at `path`: its folder's last part, or the plugin's
/// name for `.`, a skill at a repository's top.
fn skill_id<'a>(path: &'a str, name: &'a str) -> &'a str {
    if path == "." {
        name
    } else {
        path.rsplit('/').next().unwrap_or(path)
    }
}

/// Writes a pack named `plugin/<name>` of the skills in `paths` under
/// `source`, into `<within>/pack`, and answers its folder. Each folder
/// must hold a SKILL.md.
fn write_pack(
    within: &Path,
    source: &Path,
    paths: &[String],
    name: &str,
    version: &str,
    about: Option<&str>,
) -> Result<PathBuf, Error> {
    let pack = within.join("pack");
    let mut manifest = format!(
        "schema = 1\nname = {}\nversion = {}\ndescription = {}\n\n[build]\ntargets = [\"{TARGET}\"]\n",
        toml_string(&format!("plugin/{name}")),
        toml_string(version),
        toml_string(about.unwrap_or(name)),
    );
    for path in paths {
        let id = skill_id(path, name);
        let folder = source.join(path);
        if !folder.join(SKILL_FILE).is_file() {
            return Err(Error::Invalid(format!(
                "there is no {SKILL_FILE} in {path}"
            )));
        }
        manifest.push_str(&format!(
            "\n[[capabilities]]\npath = {}\n",
            toml_string(&format!("capabilities/{id}"))
        ));
        let into = pack.join("capabilities").join(id);
        let files = files_of(&folder)?;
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
                toml_string(version),
                toml_string(&about),
                listed.join(", ")
            ),
        )
        .map_err(writing)?;
    }
    std::fs::write(pack.join("tuff-pack.toml"), manifest).map_err(writing)?;
    Ok(pack)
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

/// What Tuff is asked to plan.
enum Want<'a> {
    /// A new pack, at `pack_root`, named `name` or after the pack.
    Install {
        ready: &'a Ready,
        name: Option<&'a str>,
    },
    /// The installed plugin moved to the release made ready.
    Update {
        ready: &'a Ready,
        installed: &'a Plugin,
    },
    Remove {
        installed: &'a Plugin,
    },
}

/// Plans a change to the workspace at `dir`. `None` for an update to the
/// release installed already.
fn tuff_plan(dir: &Path, want: &Want, trusted: bool) -> Result<Option<(Made, TuffPlan)>, Error> {
    std::fs::create_dir_all(dir)
        .map_err(|e| Error::Invalid(format!("making {}: {e}", dir.display())))?;
    let workspace = Workspace::init(dir).map_err(tuff_error)?;
    let targets = [TARGET.to_string()];
    let lock = tuff_core::lockfile::require_lockfile(dir).map_err(tuff_error)?;
    // A member whose id another pack holds, said in the server's words
    // before Tuff refuses in its own.
    let taken_by_others = |artifact: &tuff_core::pack::PackArtifact, ours: Option<&str>| {
        let mine = ours.map(|p| lock.pack_members(p)).unwrap_or_default();
        let members = tuff_packs::inspect::members(artifact).map_err(tuff_error)?;
        let taken: Vec<String> = members
            .iter()
            .filter(|m| lock.capabilities.contains_key(&m.id) && !mine.contains(&m.id))
            .map(|m| m.id.clone())
            .collect();
        if taken.is_empty() {
            Ok(())
        } else {
            Err(Error::Conflict(format!(
                "the project has skills named {} already",
                taken.join(", ")
            )))
        }
    };
    // Each member's description and whether it runs code, as Tuff reads
    // the pack built; none for a removal.
    let described = |artifact: &tuff_core::pack::PackArtifact| {
        tuff_packs::inspect::members(artifact)
            .map_err(tuff_error)
            .map(|members| {
                members
                    .into_iter()
                    .map(|m| (m.id, (m.description, m.runs_code)))
                    .collect::<std::collections::HashMap<String, (String, bool)>>()
            })
    };
    let (plan, mut notes, pack, version, name, op, about) = match want {
        Want::Install { ready, name } => {
            let built = build_for_targets(&ready.root, &targets).map_err(tuff_error)?;
            let meta = &built.artifact.metadata;
            if !lock.pack_members(&meta.name).is_empty() {
                return Err(Error::Conflict(format!(
                    "the pack {} is installed already",
                    meta.name
                )));
            }
            taken_by_others(&built.artifact, None)?;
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
            let plan = plan_install(&workspace, &built.artifact, &ready.source, &targets)
                .map_err(tuff_error)?;
            let (pack, version) = (meta.name.clone(), meta.version.clone());
            let notes = ready.notes.iter().chain(&built.notes).cloned().collect();
            let about = described(&built.artifact)?;
            (plan, notes, pack, version, name, Op::Install, about)
        }
        Want::Update { ready, installed } => {
            // The release installed already: for a repository, Tuff plans
            // a change even at the same commit, so it is asked first.
            if ready.fingerprint == installed.fingerprint {
                return Ok(None);
            }
            let built = build_for_targets(&ready.root, &targets).map_err(tuff_error)?;
            let meta = &built.artifact.metadata;
            if meta.name != installed.pack {
                return Err(Error::Invalid(format!(
                    "the source holds the pack {}, not {}",
                    meta.name, installed.pack
                )));
            }
            taken_by_others(&built.artifact, Some(&installed.pack))?;
            let request = UpdateRequest {
                pack: &installed.pack,
                artifact: &built.artifact,
                source: &ready.source,
                targets: &[],
                force: false,
            };
            let Some(plan) = plan_update(&workspace, request).map_err(tuff_error)? else {
                return Ok(None);
            };
            let version = meta.version.clone();
            let notes = ready.notes.iter().chain(&built.notes).cloned().collect();
            let (pack, name) = (installed.pack.clone(), installed.name.clone());
            let about = described(&built.artifact)?;
            (plan, notes, pack, version, name, Op::Update, about)
        }
        Want::Remove { installed } => {
            let plan = plan_remove(&workspace, &installed.pack, false).map_err(tuff_error)?;
            let (pack, version) = (installed.pack.clone(), installed.version.clone());
            (
                plan,
                Vec::new(),
                pack,
                version,
                installed.name.clone(),
                Op::Remove,
                Default::default(),
            )
        }
    };
    let mut skills = Vec::new();
    let mut mcp_servers = Vec::new();
    for m in &plan.members {
        let (description, runs_code) = about.get(&m.id).cloned().unwrap_or_default();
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
                    description,
                    runs_code,
                });
            }
            "mcp-server" => mcp_servers.push(PlannedServer {
                name: m.id.clone(),
                change: change_word(&m.change),
                description,
                runs_code,
            }),
            kind => notes.push(format!(
                "{} is a {kind}, which this server does not use",
                m.id
            )),
        }
    }
    notes.extend(plan.notes.iter().cloned());
    let arriving: Vec<&str> = mcp_servers
        .iter()
        .filter(|m| m.change == "new")
        .map(|m| m.name.as_str())
        .collect();
    if !arriving.is_empty() && op != Op::Remove {
        notes.push(format!(
            "its MCP servers wait for a person to add them, each with its own sign-in: {}",
            arriving.join(", ")
        ));
    }
    if let Want::Remove { installed } = want {
        let added: Vec<&str> = installed
            .servers
            .iter()
            .filter_map(|w| w.added.as_deref())
            .collect();
        if !added.is_empty() {
            notes.push(format!(
                "the MCP servers a person added from it stay, as they are the person's: {}",
                added.join(", ")
            ));
        }
    }
    let source_fingerprint = match want {
        Want::Install { ready, .. } | Want::Update { ready, .. } => ready.fingerprint.clone(),
        Want::Remove { .. } => String::new(),
    };
    let scan = match want {
        Want::Install { ready, .. } | Want::Update { ready, .. } => {
            Some(crate::plugin_scan::scan(&every_file(&ready.root)?))
        }
        Want::Remove { .. } => None,
    };
    let made = Made {
        source_fingerprint,
        fingerprint: plan.fingerprint.clone(),
        op,
        name,
        pack,
        version,
        from_version: plan.installed.as_ref().map(|r| r.version.clone()),
        trusted,
        skills,
        mcp_servers,
        notes,
        take_over: false,
        scan,
    };
    Ok(Some((made, plan)))
}

/// The MCP servers of a pack now installed in the workspace at `dir`, as
/// Tuff wrote them to `.agents/mcp.json`, none of them added yet.
fn servers_installed(dir: &Path, pack: &str) -> Result<Vec<WaitingServer>, Error> {
    let lock = tuff_core::lockfile::require_lockfile(dir).map_err(tuff_error)?;
    let config = match std::fs::read_to_string(dir.join(".agents/mcp.json")) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .map_err(|e| Error::Invalid(format!("reading .agents/mcp.json: {e}")))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::Invalid(format!("reading .agents/mcp.json: {e}"))),
    };
    let names = |v: &Value| -> Vec<String> {
        v.as_object()
            .map(|o| o.keys().cloned().collect())
            .unwrap_or_default()
    };
    let mut out = Vec::new();
    for id in lock.pack_members(pack) {
        let entry = &config["mcpServers"][&id];
        if let Some(url) = entry["url"].as_str() {
            out.push(WaitingServer {
                name: id,
                transport: "http".into(),
                url: Some(url.to_string()),
                command: Vec::new(),
                env: Vec::new(),
                headers: names(&entry["headers"]),
                added: None,
            });
        } else if let Some(command) = entry["command"].as_str() {
            let mut line = vec![command.to_string()];
            line.extend(
                entry["args"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|a| a.as_str().map(str::to_string)),
            );
            out.push(WaitingServer {
                name: id,
                transport: "stdio".into(),
                url: None,
                command: line,
                env: names(&entry["env"]),
                headers: Vec::new(),
                added: None,
            });
        }
    }
    Ok(out)
}

/// The skills of a pack now installed in the workspace at `dir`, each
/// with its files: the pack's members Tuff locked that are skills.
fn skills_installed(dir: &Path, pack: &str) -> Result<Vec<SkillFiles>, Error> {
    let lock = tuff_core::lockfile::require_lockfile(dir).map_err(tuff_error)?;
    let mut out = Vec::new();
    for id in lock.pack_members(pack) {
        let folder = dir.join(".agents/skills").join(&id);
        if name_ok(&id) && folder.join(SKILL_FILE).is_file() {
            out.push((id, files_of(&folder)?));
        }
    }
    Ok(out)
}

/// Runs `work` on a blocking thread, as Tuff's calls write files.
async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Error> + Send + 'static,
) -> Result<T, Error> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|e| Error::Invalid(format!("the plugin's work stopped: {e}")))?
}

/// The agents whose current settings name any of `skills`, each as
/// `<agent> (<skill>)`.
async fn naming<C: GenericClient>(
    c: &C,
    project_id: &str,
    skills: &[String],
) -> Result<Vec<String>, Error> {
    if skills.is_empty() {
        return Ok(Vec::new());
    }
    Ok(c.query(
        "SELECT m.name, s.skill FROM agent_runtime.members m
         JOIN LATERAL (SELECT settings FROM agent_runtime.agent_revisions r
                       WHERE r.member_id = m.id ORDER BY revision DESC LIMIT 1) r ON true
         CROSS JOIN LATERAL jsonb_array_elements_text(coalesce(r.settings -> 'skills', '[]')) s(skill)
         WHERE m.project_id::text = $1 AND m.kind = 'agent' AND s.skill = ANY ($2)
         ORDER BY m.name, s.skill",
        &[&project_id, &skills],
    )
    .await?
    .iter()
    .map(|r| format!("{} ({})", r.get::<_, String>(0), r.get::<_, String>(1)))
    .collect())
}

/// Refuses a plan whose plugin or skills take names the project uses, a
/// plugin of that name for an install or a library skill that is not this
/// plugin's, and one that takes away a skill an agent names.
async fn check_plan<C: GenericClient>(c: &C, project_id: &str, made: &Made) -> Result<(), Error> {
    let installed = c
        .query_opt(
            "SELECT skills FROM agent_runtime.plugins WHERE project_id::text = $1 AND name = $2",
            &[&project_id, &made.name],
        )
        .await?
        .map(|r| r.get::<_, Vec<String>>(0));
    match (made.op, &installed) {
        (Op::Install, Some(_)) => {
            return Err(Error::Conflict(format!(
                "the plugin {} is installed already",
                made.name
            )));
        }
        (Op::Update | Op::Remove, None) => {
            return Err(Error::NotFound(format!("the plugin {}", made.name)));
        }
        _ => {}
    }
    let ours = installed.unwrap_or_default();
    let library = skill_library::list(c, project_id).await?;
    let taken: Vec<&str> = made
        .skills
        .iter()
        .filter(|s| s.change != "removed" && !ours.contains(&s.name) && !made.take_over)
        .filter(|s| library.iter().any(|l| l.name == s.name))
        .map(|s| s.name.as_str())
        .collect();
    if !taken.is_empty() {
        return Err(Error::Conflict(format!(
            "the project has skills named {} already",
            taken.join(", ")
        )));
    }
    let going: Vec<String> = made
        .skills
        .iter()
        .filter(|s| s.change == "removed")
        .map(|s| s.name.clone())
        .collect();
    let named = naming(c, project_id, &going).await?;
    if !named.is_empty() {
        return Err(Error::Conflict(format!(
            "the plan takes away skills agents name: {}; change their skills first",
            named.join(", ")
        )));
    }
    Ok(())
}

/// Keeps a plan for an hour and records it.
async fn keep(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    source: Option<&Source>,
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
                &source.map(|s| serde_json::to_value(s).unwrap_or_default()),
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

/// A source fetched as far as it is before the blocking work: an
/// archive downloaded, or a repository's address, checked out there.
enum Fetched {
    Archive(Archive, Vec<u8>),
    Git {
        url: String,
        git_ref: Option<String>,
        path: Option<String>,
        paths: Vec<String>,
    },
}

/// Fetches a source: downloads an archive. A repository is checked out
/// later, by [`ready`], since `git` blocks.
async fn fetch(http: &Outbound, source: &Source) -> Result<Fetched, Error> {
    Ok(match source {
        Source::Archive(a) => Fetched::Archive(
            a.clone(),
            download::fetch(http, &a.url, download::MAX_DOWNLOAD).await?,
        ),
        Source::Git {
            url,
            git_ref,
            path,
            paths,
        } => {
            // `git` connects by itself, so this is checked just before. A
            // path on this machine is only for tests ([`problems`]).
            if url.starts_with("https://") {
                http.to(url).await.map_err(Error::Invalid)?;
            }
            Fetched::Git {
                url: url.clone(),
                git_ref: git_ref.clone(),
                path: path.clone(),
                paths: paths.clone(),
            }
        }
    })
}

/// Whether the `git` program runs on this machine.
pub async fn git_ready() -> bool {
    tokio::process::Command::new("git")
        .arg("--version")
        .stdin(std::process::Stdio::null())
        .output()
        .await
        .is_ok_and(|out| out.status.success())
}

/// A pack ready for Tuff: its folder, where Tuff's lock will say it came
/// from, its source's fingerprint and what reading it had to say. The
/// temporary folders holding it are kept until it is dropped.
struct Ready {
    root: PathBuf,
    source: PackSource,
    fingerprint: String,
    notes: Vec<String>,
    _kept: Vec<Box<dyn std::any::Any + Send>>,
}

/// Unpacks an archive or checks out a repository, for Tuff to plan.
fn ready(fetched: &Fetched, name: Option<&str>) -> Result<Ready, Error> {
    match fetched {
        Fetched::Archive(a, bytes) => {
            let (tmp, root) = unpack(bytes, a, name)?;
            Ok(Ready {
                root,
                source: PackSource::Artifact(PackArtifactSource { registry: None }),
                fingerprint: a.fingerprint.clone(),
                notes: Vec::new(),
                _kept: vec![Box::new(tmp)],
            })
        }
        Fetched::Git {
            url,
            git_ref,
            paths,
            ..
        } if !paths.is_empty() => skills_from_repository(url, git_ref.as_deref(), paths, name),
        Fetched::Git {
            url, git_ref, path, ..
        } => {
            let checked_out = checkout(CheckoutRequest {
                url,
                path: path.as_deref(),
                git_ref: git_ref.as_deref(),
                plugin: None,
                allow_remote: false,
            })
            .map_err(tuff_error)?;
            let pack = source_pack_of(&checked_out).map_err(tuff_error)?;
            Ok(Ready {
                root: pack.root.clone(),
                fingerprint: format!("git:{}", checked_out.source.git_ref),
                source: PackSource::Git(checked_out.source.clone()),
                notes: pack.notes.clone(),
                _kept: vec![Box::new(checked_out), Box::new(pack)],
            })
        }
    }
}

/// Checks out a repository that is no pack (RFC 0054), at `git_ref` or
/// its default branch, and writes a pack of the skills in `paths`. Its
/// fingerprint is the commit, so a later commit is an update.
fn skills_from_repository(
    url: &str,
    git_ref: Option<&str>,
    paths: &[String],
    name: Option<&str>,
) -> Result<Ready, Error> {
    use tuff_core::git;
    // A commit is checked out after a full clone; a tag or branch is
    // cloned at itself; nothing named, the default branch.
    let commit_like =
        |r: &str| r.len() >= 7 && r.len() <= 40 && r.bytes().all(|b| b.is_ascii_hexdigit());
    let (guard, checkout, _) = match git_ref {
        Some(r) if commit_like(r) => git::clone_to_temp(url, Some(r)),
        Some(r) => git::clone_tag_to_temp(url, r),
        None => git::clone_to_temp(url, None),
    }
    .map_err(tuff_error)?;
    let commit = git::resolve_ref(&checkout).map_err(tuff_error)?;
    let tmp = TempFolder::new()?;
    let name = name.unwrap_or_default();
    // The commit's first digits in the version, so each commit is a
    // release of its own to Tuff.
    let version = format!("0.0.0-g{}", &commit[..12.min(commit.len())]);
    let root = write_pack(&tmp.0, &checkout, paths, name, &version, None)?;
    Ok(Ready {
        root,
        source: PackSource::Artifact(PackArtifactSource { registry: None }),
        fingerprint: format!("git:{commit}"),
        notes: Vec::new(),
        _kept: vec![Box::new(tmp), Box::new(guard)],
    })
}

/// A plan that changes only an installed plugin's trust, to `to`, kept
/// for applying.
async fn trust_only(
    pool: &Pool,
    actor: &Actor,
    project_id: &str,
    p: &Plugin,
    s: &Source,
    to: bool,
) -> Result<Planned, Error> {
    let made = Made {
        fingerprint: trust_fingerprint(p, to),
        op: Op::Update,
        name: p.name.clone(),
        pack: p.pack.clone(),
        version: p.version.clone(),
        from_version: Some(p.version.clone()),
        trusted: to,
        skills: Vec::new(),
        mcp_servers: Vec::new(),
        notes: vec![if to {
            "only its trust changes: its skills are the project's own from now".into()
        } else {
            "only its trust changes: its skills are outside content from now".into()
        }],
        source_fingerprint: p.fingerprint.clone(),
        take_over: false,
        scan: None,
    };
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    let out = keep(&tx, actor, project_id, Some(s), made).await?;
    tx.commit().await?;
    Ok(Planned::Plan(out))
}

/// Whether `s` names the repository `p` is installed from (`now`) at the
/// very commit installed, in full: what a person can have checked, so a
/// plugin from a repository may be trusted only so (RFC 0055).
fn pinned_to(s: &Source, now: &Source, p: &Plugin) -> bool {
    match (s, now) {
        (
            Source::Git {
                url,
                git_ref: Some(commit),
                path,
                paths,
            },
            Source::Git {
                url: url_now,
                path: path_now,
                paths: paths_now,
                ..
            },
        ) => {
            url == url_now
                && path == path_now
                && paths == paths_now
                && full_commit(commit)
                && p.fingerprint == format!("git:{commit}")
        }
        _ => false,
    }
}

/// A commit named in full, 40 hexadecimal digits.
fn full_commit(r: &str) -> bool {
    r.len() == 40 && r.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The fingerprint of a plan that changes only a plugin's trust: what it
/// is installed from, and its trust before and after, so a plan made
/// before the plugin changed is not applied after.
fn trust_fingerprint(p: &Plugin, to: bool) -> String {
    format!("trust:{}:{}:{}", p.fingerprint, p.trusted, to)
}

/// Applies a plan that changes only an installed plugin's trust.
async fn apply_trust(
    pool: &Pool,
    actor: &Actor,
    project_id: &str,
    plan_id: &str,
    shown: &Made,
    installed: &Plugin,
) -> Result<Applied, Error> {
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    if trust_fingerprint(installed, shown.trusted) != shown.fingerprint {
        end_plan(&tx, plan_id, "replaced").await?;
        tx.commit().await?;
        return Ok(Applied::Gone(format!(
            "the plugin {} changed since the plan was made: ask for a new one",
            shown.name
        )));
    }
    tx.execute(
        "UPDATE agent_runtime.plugins SET trusted = $3, updated_at = now()
         WHERE project_id::text = $1 AND name = $2",
        &[&project_id, &shown.name, &shown.trusted],
    )
    .await?;
    end_plan(&tx, plan_id, "applied").await?;
    audit::append(
        &tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "plugin.updated".into(),
            target_kind: "plugin".into(),
            target_id: shown.name.clone(),
            data: audit::data(&json!({
                "plan": plan_id,
                "version": installed.version,
                "from_version": installed.version,
                "fingerprint": installed.fingerprint,
                "trusted": shown.trusted,
                "was_trusted": installed.trusted,
                "skills": installed.skills,
                "skills_removed": [],
            })),
        },
    )
    .await?;
    let plugin = get(&*tx, project_id, &shown.name).await?;
    tx.commit().await?;
    Ok(Applied::Updated(plugin))
}

/// The installed plugin's source, as recorded.
fn source_of(plugin: &Plugin) -> Result<Source, Error> {
    serde_json::from_value(plugin.source.clone())
        .map_err(|e| Error::Invalid(format!("the plugin's source: {e}")))
}

/// Makes a plan for an application and keeps it: what installing,
/// updating or removing the plugin would do, nothing written but the
/// workspace's empty lock. An update from the source installed, or to the
/// release installed, makes no plan.
pub async fn plan(
    pool: &Pool,
    home: &Home,
    http: &Outbound,
    actor: &Actor,
    project_id: &str,
    req: PlanRequest,
) -> Result<Planned, Error> {
    let problems = problems(&req, home.allow_local);
    if !problems.is_empty() {
        return Err(Error::Invalid(problems.join("; ")));
    }
    let installed = match (req.op, &req.name) {
        (Op::Update | Op::Remove, Some(name)) => {
            let conn = pool.get().await?;
            Some(get(&**conn, project_id, name).await?)
        }
        _ => None,
    };
    let source = match (req.op, &installed) {
        (Op::Remove, _) => None,
        (Op::Update, Some(p)) => {
            let now = source_of(p)?;
            let git = matches!(now, Source::Git { .. });
            match req.source.clone() {
                // A repository is looked up again: its tag or branch may
                // name a newer commit now.
                // The commit installed, named in full: a person checked it
                // and may trust it, or take that back (RFC 0055).
                Some(s) if pinned_to(&s, &now, p) && req.trusted == p.trusted => {
                    return Ok(Planned::Unchanged(p.clone()));
                }
                Some(s) if pinned_to(&s, &now, p) => {
                    return trust_only(pool, actor, project_id, p, &s, req.trusted).await;
                }
                None if git => Some(now),
                Some(s) if git && s == now => Some(s),
                None => return Ok(Planned::Unchanged(p.clone())),
                Some(s) if s == now && req.trusted == p.trusted => {
                    return Ok(Planned::Unchanged(p.clone()));
                }
                // Only its trust changes: nothing for Tuff to do.
                Some(s) if s == now => {
                    return trust_only(pool, actor, project_id, p, &s, req.trusted).await;
                }
                Some(s) => Some(s),
            }
        }
        _ => req.source.clone(),
    };
    if matches!(source, Some(Source::Git { .. })) && !git_ready().await {
        return Ok(Planned::GitMissing);
    }
    let fetched = match &source {
        Some(s) => Some(fetch(http, s).await?),
        None => None,
    };
    let _one = WORKING.lock().await;
    let (dir, name, trusted, op, kept) = (
        home.workspace(project_id),
        req.name.clone(),
        req.trusted,
        req.op,
        installed.clone(),
    );
    let made = blocking(move || {
        let readied = match &fetched {
            Some(f) => Some(ready(f, name.as_deref())?),
            None => None,
        };
        let want = match (op, &readied, &kept) {
            (Op::Install, Some(ready), _) => Want::Install {
                ready,
                name: name.as_deref(),
            },
            (Op::Update, Some(ready), Some(installed)) => Want::Update { ready, installed },
            (Op::Remove, None, Some(installed)) => Want::Remove { installed },
            _ => return Err(Error::Invalid("this plan cannot be made".into())),
        };
        Ok(tuff_plan(&dir, &want, trusted)?.map(|(made, _)| made))
    })
    .await?;
    let Some(mut made) = made else {
        return Ok(Planned::Unchanged(
            installed.ok_or_else(|| Error::Invalid("nothing to plan".into()))?,
        ));
    };
    made.take_over = req.take_over;
    if let Some(scan) = made.scan.as_mut() {
        crate::plugin_libraries::look_up(http.trusted(), home.osv.as_deref(), scan).await;
    }
    let mut conn = pool.get().await?;
    let tx = conn.transaction().await?;
    check_plan(&*tx, project_id, &made).await?;
    let out = keep(&tx, actor, project_id, source.as_ref(), made).await?;
    tx.commit().await?;
    Ok(Planned::Plan(out))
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
        servers: Vec<WaitingServer>,
        lock: String,
    },
    Changed(Box<Made>),
    Gone(String),
}

/// Applies a kept plan when it is still the change shown: the source is
/// planned again, and Tuff applies the new plan only when its fingerprint
/// is `fingerprint`. Then the plugin's skills are saved to or removed from
/// the library and the plugin recorded, in one transaction; if that
/// fails, the workspace is put back as it was.
pub async fn apply(
    pool: &Pool,
    home: &Home,
    http: &Outbound,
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
    let source: Option<Source> = row
        .get::<_, Option<Value>>(0)
        .map(serde_json::from_value)
        .transpose()
        .map_err(|e| Error::Invalid(format!("the plan's source: {e}")))?;
    let shown: Made =
        serde_json::from_value(row.get(1)).map_err(|e| Error::Invalid(format!("the plan: {e}")))?;
    if fingerprint != shown.fingerprint {
        return Err(Error::Invalid(format!(
            "{fingerprint} is not the fingerprint of the plan {plan_id}"
        )));
    }
    let installed = match shown.op {
        Op::Install => None,
        Op::Update | Op::Remove => match get(&**conn, project_id, &shown.name).await {
            Ok(p) => Some(p),
            Err(Error::NotFound(_)) => {
                return Ok(Applied::Gone(format!(
                    "the plugin {} is not installed now",
                    shown.name
                )));
            }
            Err(e) => return Err(e),
        },
    };
    drop(conn);
    if let Some(p) = &installed
        && shown.fingerprint.starts_with("trust:")
    {
        return apply_trust(pool, actor, project_id, plan_id, &shown, p).await;
    }
    if matches!(source, Some(Source::Git { .. })) && !git_ready().await {
        return Ok(Applied::GitMissing);
    }
    let fetched = match &source {
        Some(s) => Some(fetch(http, s).await?),
        None => None,
    };
    let _one = WORKING.lock().await;
    let dir = home.workspace(project_id);
    let (name, trusted, approved, op, kept) = (
        shown.name.clone(),
        shown.trusted,
        fingerprint.to_string(),
        shown.op,
        installed.clone(),
    );
    let wrote = blocking(move || {
        let readied = match &fetched {
            Some(f) => Some(ready(f, Some(&name))?),
            None => None,
        };
        let want = match (op, &readied, &kept) {
            (Op::Install, Some(ready), _) => Want::Install {
                ready,
                name: Some(&name),
            },
            (Op::Update, Some(ready), Some(installed)) => Want::Update { ready, installed },
            (Op::Remove, None, Some(installed)) => Want::Remove { installed },
            _ => return Err(Error::Invalid("this plan cannot be applied".into())),
        };
        let Some((made, tuff)) = tuff_plan(&dir, &want, trusted)? else {
            return Ok(Wrote::Gone(format!(
                "the plugin {name} is at this release already"
            )));
        };
        if made.fingerprint != approved {
            return Ok(Wrote::Changed(Box::new(made)));
        }
        let backup = Backup::take(&dir)?;
        let workspace = Workspace::open(&dir).map_err(tuff_error)?;
        match apply_approved(&workspace, &Baselines::in_workspace(), tuff, &approved) {
            Ok(Approval::Applied(_)) => {}
            Ok(Approval::Changed(_)) => {
                backup.drop_copy();
                return Ok(Wrote::Changed(Box::new(made)));
            }
            Err(e) => {
                backup.restore()?;
                return Err(tuff_error(e));
            }
        }
        let read = || -> Result<_, Error> {
            let (skills, servers) = match op {
                Op::Remove => (Vec::new(), Vec::new()),
                _ => (
                    skills_installed(&dir, &made.pack)?,
                    servers_installed(&dir, &made.pack)?,
                ),
            };
            let lock = std::fs::read_to_string(dir.join("tuff.lock"))
                .map_err(|e| Error::Invalid(format!("reading tuff.lock: {e}")))?;
            Ok((skills, servers, lock))
        };
        match read() {
            Ok((skills, servers, lock)) => Ok(Wrote::Done {
                backup,
                skills,
                servers,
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
        Wrote::Gone(why) => {
            let tx = conn.transaction().await?;
            end_plan(&tx, plan_id, "replaced").await?;
            tx.commit().await?;
            Ok(Applied::Gone(why))
        }
        Wrote::Changed(made) => {
            let mut made = *made;
            made.take_over = shown.take_over;
            if let Some(scan) = made.scan.as_mut() {
                crate::plugin_libraries::look_up(http.trusted(), home.osv.as_deref(), scan).await;
            }
            let tx = conn.transaction().await?;
            end_plan(&tx, plan_id, "replaced").await?;
            let out = keep(&tx, actor, project_id, source.as_ref(), made).await?;
            tx.commit().await?;
            Ok(Applied::Changed(out))
        }
        Wrote::Done {
            backup,
            skills,
            servers,
            lock,
        } => {
            let recorded = async {
                let tx = conn.transaction().await?;
                let done = Done {
                    actor,
                    project_id,
                    plan_id,
                    source: source.as_ref(),
                    made: &shown,
                    installed: installed.as_ref(),
                };
                let applied = record(&tx, &done, skills, servers, &lock).await?;
                tx.commit().await?;
                Ok::<_, Error>(applied)
            }
            .await;
            match recorded {
                Ok(applied) => {
                    backup.drop_copy();
                    Ok(applied)
                }
                Err(e) => {
                    blocking(move || backup.restore()).await?;
                    Err(e)
                }
            }
        }
    }
}

/// Refuses taking over a library skill whose files are not the plugin's
/// exactly: by path and SHA-256, the way the library compares a save.
async fn take_over(
    tx: &Transaction<'_>,
    project_id: &str,
    skills: &[SkillFiles],
) -> Result<(), Error> {
    let library = skill_library::list(tx, project_id).await?;
    for (name, files) in skills {
        if !library.iter().any(|l| &l.name == name) {
            continue;
        }
        let now = skill_library::get(tx, project_id, name, None).await?;
        let mut have: Vec<(String, String)> = now
            .files
            .iter()
            .map(|f| (f.path.clone(), f.sha256.clone()))
            .collect();
        let mut theirs: Vec<(String, String)> = files
            .iter()
            .map(|(path, bytes)| {
                use sha2::Digest;
                (path.clone(), hex(&sha2::Sha256::digest(bytes)))
            })
            .collect();
        have.sort();
        theirs.sort();
        if have != theirs {
            return Err(Error::Conflict(format!(
                "the project's skill {name} is not the plugin's: its files differ, so it was not taken over"
            )));
        }
    }
    Ok(())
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

/// What was applied, for [`record`].
struct Done<'a> {
    actor: &'a Actor,
    project_id: &'a str,
    plan_id: &'a str,
    source: Option<&'a Source>,
    made: &'a Made,
    installed: Option<&'a Plugin>,
}

/// Saves the skills an applied plan left installed to the library,
/// removes those it took away, and records the plugin.
async fn record(
    tx: &Transaction<'_>,
    done: &Done<'_>,
    skills: Vec<SkillFiles>,
    mut servers: Vec<WaitingServer>,
    lock: &str,
) -> Result<Applied, Error> {
    // A server a person added from the release before stays added.
    if let Some(p) = done.installed {
        for w in &mut servers {
            w.added = p
                .servers
                .iter()
                .find(|old| old.name == w.name)
                .and_then(|old| old.added.clone());
        }
    }
    let servers = serde_json::to_value(&servers).unwrap_or_default();
    let (actor, project_id, made) = (done.actor, done.project_id, done.made);
    tx.execute(
        "SELECT pg_advisory_xact_lock(hashtext('plugin ' || $1 || ' ' || $2))",
        &[&project_id, &made.name],
    )
    .await?;
    check_plan(tx, project_id, made).await?;
    if made.take_over {
        take_over(tx, project_id, &skills).await?;
    }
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
    let before = done.installed.map(|p| p.skills.clone()).unwrap_or_default();
    let gone: Vec<&String> = before.iter().filter(|n| !names.contains(n)).collect();
    for name in &gone {
        skill_library::remove(tx, actor, project_id, name).await?;
    }
    let fingerprint = match made.op {
        Op::Remove => done
            .installed
            .map(|p| p.fingerprint.clone())
            .unwrap_or_default(),
        _ => made.source_fingerprint.clone(),
    };
    let source = done
        .source
        .map(|s| serde_json::to_value(s).unwrap_or_default());
    match made.op {
        Op::Install => {
            tx.execute(
                "INSERT INTO agent_runtime.plugins
                     (project_id, name, pack, version, source, fingerprint, trusted, skills, lock,
                      servers)
                 VALUES ($1::text::uuid, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
                &[
                    &project_id,
                    &made.name,
                    &made.pack,
                    &made.version,
                    &source,
                    &fingerprint,
                    &made.trusted,
                    &names,
                    &lock,
                    &servers,
                ],
            )
            .await?;
        }
        Op::Update => {
            tx.execute(
                "UPDATE agent_runtime.plugins
                 SET version = $3, source = $4, fingerprint = $5, trusted = $6, skills = $7,
                     lock = $8, servers = $9, updated_at = now()
                 WHERE project_id::text = $1 AND name = $2",
                &[
                    &project_id,
                    &made.name,
                    &made.version,
                    &source,
                    &fingerprint,
                    &made.trusted,
                    &names,
                    &lock,
                    &servers,
                ],
            )
            .await?;
        }
        Op::Remove => {
            tx.execute(
                "DELETE FROM agent_runtime.plugins WHERE project_id::text = $1 AND name = $2",
                &[&project_id, &made.name],
            )
            .await?;
        }
    }
    end_plan(tx, done.plan_id, "applied").await?;
    let action = match made.op {
        Op::Install => "plugin.installed",
        Op::Update => "plugin.updated",
        Op::Remove => "plugin.removed",
    };
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: action.into(),
            target_kind: "plugin".into(),
            target_id: made.name.clone(),
            data: audit::data(&json!({
                "plan": done.plan_id,
                "version": made.version,
                "from_version": done.installed.map(|p| p.version.clone()),
                "source": done.source.or(None),
                "fingerprint": fingerprint,
                "trusted": made.trusted,
                "skills": names,
                "skills_removed": gone,
            })),
        },
    )
    .await?;
    Ok(match made.op {
        Op::Install => Applied::Installed(get(tx, project_id, &made.name).await?),
        Op::Update => Applied::Updated(get(tx, project_id, &made.name).await?),
        Op::Remove => Applied::Removed(made.name.clone()),
    })
}

const COLUMNS: &str =
    "name, pack, version, source, fingerprint, trusted, skills, installed_at, updated_at, servers";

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
        servers: serde_json::from_value(r.get(9)).unwrap_or_default(),
    }
}

/// A server a plugin brought, for a person to add: refused when the
/// plugin has no such server, or a person added it already.
pub async fn waiting<C: GenericClient>(
    c: &C,
    project_id: &str,
    plugin: &str,
    server: &str,
) -> Result<WaitingServer, Error> {
    let p = get(c, project_id, plugin).await?;
    let w = p
        .servers
        .into_iter()
        .find(|w| w.name == server)
        .ok_or_else(|| Error::NotFound(format!("the server {server} of the plugin {plugin}")))?;
    if let Some(added) = &w.added {
        return Err(Error::Conflict(format!(
            "the server {server} of the plugin {plugin} was added already, as {added}"
        )));
    }
    Ok(w)
}

/// Records that a person added a plugin's server as the MCP server
/// `added`, in the transaction that adds it.
pub async fn mark_added(
    tx: &Transaction<'_>,
    actor: &Actor,
    project_id: &str,
    plugin: &str,
    server: &str,
    added: &str,
) -> Result<(), Error> {
    let mut p = get(tx, project_id, plugin).await?;
    for w in &mut p.servers {
        if w.name == server {
            w.added = Some(added.to_string());
        }
    }
    tx.execute(
        "UPDATE agent_runtime.plugins SET servers = $3, updated_at = now()
         WHERE project_id::text = $1 AND name = $2",
        &[
            &project_id,
            &plugin,
            &serde_json::to_value(&p.servers).unwrap_or_default(),
        ],
    )
    .await?;
    audit::append(
        tx,
        project_id,
        Entry {
            actor: actor.clone(),
            action: "plugin.server_added".into(),
            target_kind: "plugin".into(),
            target_id: plugin.into(),
            data: audit::data(&json!({ "server": server, "added_as": added })),
        },
    )
    .await?;
    Ok(())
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

/// Those of `skills` an untrusted plugin brought: outside content, since
/// nobody checked them (RFC 0053).
pub async fn untrusted_skills<C: GenericClient>(
    c: &C,
    project_id: &str,
    skills: &[String],
) -> Result<Vec<String>, Error> {
    if skills.is_empty() {
        return Ok(Vec::new());
    }
    Ok(c.query(
        "SELECT DISTINCT s FROM agent_runtime.plugins p, unnest(p.skills) s
         WHERE p.project_id::text = $1 AND NOT p.trusted AND s = ANY ($2) ORDER BY s",
        &[&project_id, &skills],
    )
    .await?
    .iter()
    .map(|r| r.get(0))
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
            take_over: false,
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
            "an update names the plugin",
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
        let git = |url: &str, git_ref: &str| {
            request(
                Source::Git {
                    url: url.into(),
                    git_ref: Some(git_ref.into()),
                    path: Some("packs/kit".into()),
                    paths: Vec::new(),
                },
                None,
            )
        };
        assert!(problems(&git("https://example.com/kit", "v1.0.0"), false).is_empty());
        assert!(problems(&git("/tmp/kit", "v1.0.0"), true).is_empty());
        let trusted = PlanRequest {
            trusted: true,
            ..git("/tmp/kit", "--upload-pack=x")
        };
        let found = problems(&trusted, false).join("\n");
        assert!(found.contains("not an https:// address"), "{found}");
        assert!(found.contains("not a tag, branch or commit"), "{found}");
        assert!(found.contains("may be trusted"), "{found}");
        let commit = "0123456789abcdef0123456789abcdef01234567";
        let pinned = PlanRequest {
            trusted: true,
            ..git("https://example.com/kit", commit)
        };
        assert!(problems(&pinned, false).is_empty());
        let short = PlanRequest {
            trusted: true,
            ..git("https://example.com/kit", &commit[..12])
        };
        assert!(problems(&short, false).join("").contains("may be trusted"));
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
        assert!(
            matches!(g, Source::Git { ref git_ref, .. } if git_ref.as_deref() == Some("v1.0.0"))
        );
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

    /// RFC 0054: a repository's skill folders need a name, no `path`, and
    /// folders ending in a skill's name, `.` for the top.
    #[test]
    fn skills_from_a_repository_are_checked() {
        let skills = |paths: &[&str], name: Option<&str>, path: Option<&str>| PlanRequest {
            name: name.map(str::to_string),
            ..request(
                Source::Git {
                    url: "https://example.com/skills".into(),
                    git_ref: None,
                    path: path.map(str::to_string),
                    paths: paths.iter().map(|p| p.to_string()).collect(),
                },
                None,
            )
        };
        assert!(
            problems(
                &skills(&["skills/release-notes"], Some("notes"), None),
                false
            )
            .is_empty()
        );
        assert!(problems(&skills(&["."], Some("notes"), None), false).is_empty());
        let found = [
            problems(&skills(&["skills/release-notes"], None, None), false),
            problems(
                &skills(&["skills/release-notes"], Some("notes"), Some("x")),
                false,
            ),
            problems(&skills(&["skills/Bad_Name"], Some("notes"), None), false),
            problems(&skills(&["a/notes", "b/notes"], Some("notes"), None), false),
            problems(&skills(&[".", "x/notes"], Some("notes"), None), false),
        ]
        .map(|p| p.join("\n"));
        assert!(found[0].contains("given a name"), "{}", found[0]);
        assert!(found[1].contains("give no path"), "{}", found[1]);
        assert!(found[2].contains("not a skill's folder"), "{}", found[2]);
        assert!(found[3].contains("two paths end in notes"), "{}", found[3]);
        assert!(found[4].contains("two paths end in notes"), "{}", found[4]);
    }
}
