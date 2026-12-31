//! The system file, `fella.toml`: what to run, in which order, and how to
//! tell each process is ready (RFC 0001). It is read once, checked whole, and
//! turned into a `Config` whose processes are already in starting order, so the
//! supervisor never meets a name it does not know or a loop of `after`s.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Deserialize;

use crate::ready::Ready;

/// The file as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileConfig {
    name: String,
    /// Files of `NAME=value` lines whose variables every process gets.
    #[serde(default)]
    env_files: Vec<String>,
    /// Variables every process gets, after the env files.
    #[serde(default)]
    env: HashMap<String, String>,
    /// `[[process]]` in the file.
    #[serde(default, rename = "process")]
    processes: Vec<FileProcess>,
    /// `[update]`: how `fella update` moves the system to a new version.
    #[serde(default)]
    update: FileUpdate,
    /// `[start]`: what runs each time the supervisor starts (RFC 0003).
    #[serde(default)]
    start: FileStart,
}

/// The `[start]` table as written.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileStart {
    /// A program and its arguments, run before any process starts. It may
    /// rewrite this file, which is read again after it.
    #[serde(default)]
    before: Vec<String>,
}

/// The `[update]` table as written. Each command is a program and its
/// arguments, run with the processes' shared environment (RFC 0002).
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileUpdate {
    #[serde(default)]
    keep: Option<usize>,
    #[serde(default)]
    wait: Option<u64>,
    #[serde(default)]
    prepare: Vec<String>,
    #[serde(default)]
    drain: Vec<String>,
    #[serde(default)]
    backup: Vec<String>,
    #[serde(default)]
    check: Vec<String>,
    #[serde(default)]
    resume: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileProcess {
    name: String,
    /// The program and its arguments, as a list: no shell reads it.
    run: Vec<String>,
    #[serde(default)]
    dir: Option<String>,
    /// Files of `NAME=value` lines whose variables this process alone gets.
    #[serde(default)]
    env_files: Vec<String>,
    #[serde(default)]
    env: HashMap<String, String>,
    /// Variables read from the system's own store as the process starts: the
    /// name of each, and the service its value is kept under.
    #[serde(default)]
    secrets: HashMap<String, String>,
    #[serde(default)]
    after: Vec<String>,
    #[serde(default)]
    ready: Option<String>,
    #[serde(default = "default_ready_seconds")]
    ready_timeout: u64,
    #[serde(default)]
    once: bool,
    #[serde(default)]
    optional: bool,
    #[serde(default = "default_stop_seconds")]
    stop_timeout: u64,
}

fn default_ready_seconds() -> u64 {
    60
}

fn default_stop_seconds() -> u64 {
    10
}

/// The system file, checked, its processes in the order they start.
#[derive(Debug, Clone)]
pub struct Config {
    pub name: String,
    /// The file itself, as an absolute path.
    pub path: PathBuf,
    /// The variables every process gets: the env files, then `env`.
    pub env: Vec<(String, String)>,
    pub processes: Vec<Process>,
    pub update: Update,
    /// Run before any process starts, each time the supervisor starts (RFC
    /// 0003): a program and its arguments, or nothing.
    pub before_start: Vec<String>,
}

impl Config {
    /// Gives a secret's value to the processes that read it, in place of the
    /// store's, for as long as this `Config` is used.
    pub fn give(&mut self, name: &str, value: &str) {
        for p in &mut self.processes {
            if p.secrets.iter().any(|(n, _)| n == name) {
                p.secrets.retain(|(n, _)| n != name);
                p.env.push((name.into(), value.into()));
            }
        }
    }
}

/// How `fella update` treats this version of the system (RFC 0002). A
/// command left out is a step skipped.
#[derive(Debug, Clone, Default)]
pub struct Update {
    /// Old versions kept beside the current one.
    pub keep: usize,
    /// How long the system may take to be up after a switch.
    pub wait: Duration,
    /// Run from the new version before anything stops: proves it runs here.
    pub prepare: Vec<String>,
    /// Run from the running version: stop taking on work, let work end.
    pub drain: Vec<String>,
    /// Run from the running version once drained: keep a checked copy of
    /// the data.
    pub backup: Vec<String>,
    /// Run once the new version is up: the system is healthy.
    pub check: Vec<String>,
    /// Run from whichever version runs at the end: take on work again.
    pub resume: Vec<String>,
}

/// One process, ready to run.
#[derive(Debug, Clone)]
pub struct Process {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub dir: PathBuf,
    /// Added to the supervisor's own environment: the file's env files,
    /// then its `env`, then the process's own env files and `env`, later ones
    /// winning.
    pub env: Vec<(String, String)>,
    /// Variables whose values are in the system's own store (`keystore`),
    /// each with the service it is under. Read only as the process starts.
    pub secrets: Vec<(String, String)>,
    pub after: Vec<String>,
    pub ready: Option<Ready>,
    pub ready_timeout: Duration,
    /// Runs to the end once, such as a migration; its success is its
    /// readiness.
    pub once: bool,
    /// Its failure does not hold back the processes after it.
    pub optional: bool,
    pub stop_timeout: Duration,
}

/// Reads and checks the system file at `path`.
pub fn load(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let path = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let base = path.parent().unwrap_or(Path::new("/")).to_path_buf();
    parse(&text, &path, &base, &crate::places::home())
}

/// Turns the file's text into a `Config`. `base` is the folder relative
/// paths are read from; `home` is what a leading `~` means.
fn parse(text: &str, path: &Path, base: &Path, home: &Path) -> Result<Config, String> {
    // fella 0.4.0 and earlier called a process a part. Said plainly, rather
    // than as the unknown field it now is.
    if let Ok(table) = text.parse::<toml::Table>()
        && table.contains_key("part")
    {
        return Err(format!(
            "{}: [[part]] is now [[process]]: rename each one in the file",
            path.display()
        ));
    }
    let file: FileConfig = toml::from_str(text).map_err(|e| format!("{}: {e}", path.display()))?;
    check_name("the file's name", &file.name)?;
    if file.processes.is_empty() {
        return Err("the file has no [[process]]".into());
    }
    let tilde = |s: &str| expand(s, home);

    // Shared variables: the env files in order, then `env`.
    let read = |files: &[String]| -> Result<Vec<(String, String)>, String> {
        let mut out = Vec::new();
        for f in files {
            let at = base.join(tilde(f));
            let bad = |e: String| format!("env file {}: {e}", at.display());
            let text = std::fs::read_to_string(&at).map_err(|e| bad(e.to_string()))?;
            out.extend(env_lines(&text).map_err(bad)?);
        }
        Ok(out)
    };
    let mut shared = read(&file.env_files)?;
    shared.extend(sorted(&file.env, &tilde));

    let names: HashSet<&str> = file.processes.iter().map(|p| p.name.as_str()).collect();
    if names.len() != file.processes.len() {
        return Err("two processes have the same name".into());
    }
    let mut processes = Vec::new();
    for p in &file.processes {
        check_name("a process's name", &p.name)?;
        let Some((program, args)) = p.run.split_first() else {
            return Err(format!("process {}: run is empty", p.name));
        };
        for a in &p.after {
            if a == &p.name {
                return Err(format!("process {}: it cannot start after itself", p.name));
            }
            if !names.contains(a.as_str()) {
                return Err(format!(
                    "process {}: after names no process called {a}",
                    p.name
                ));
            }
        }
        if p.once && p.ready.is_some() {
            return Err(format!(
                "process {}: a process run once is ready when it ends well; leave out ready",
                p.name
            ));
        }
        let ready = match &p.ready {
            // `~` may follow `unix://`, as in `unix://~/app/broker.sock`.
            Some(r) => {
                let r = match r.strip_prefix("unix://") {
                    Some(path) => format!("unix://{}", tilde(path)),
                    None => r.clone(),
                };
                Some(Ready::parse(&r).map_err(|e| format!("process {}: {e}", p.name))?)
            }
            None => None,
        };
        let mut env = shared.clone();
        env.extend(read(&p.env_files).map_err(|e| format!("process {}: {e}", p.name))?);
        env.extend(sorted(&p.env, &tilde));
        processes.push(Process {
            name: p.name.clone(),
            program: tilde(program),
            args: args.iter().map(|a| tilde(a)).collect(),
            dir: match &p.dir {
                Some(d) => base.join(tilde(d)),
                None => base.to_path_buf(),
            },
            env,
            secrets: sorted(&p.secrets, &|s: &str| s.to_string()),
            after: p.after.clone(),
            ready,
            ready_timeout: Duration::from_secs(p.ready_timeout),
            once: p.once,
            optional: p.optional,
            stop_timeout: Duration::from_secs(p.stop_timeout),
        });
    }
    let u = &file.update;
    // A program given as a path relative to this file, such as
    // `bin/desk`, is the one in this version's folder.
    let command = |c: &[String]| -> Vec<String> {
        let mut out: Vec<String> = c.iter().map(|a| tilde(a)).collect();
        if let Some(program) = out.first_mut()
            && program.contains('/')
            && !program.starts_with('/')
        {
            *program = base.join(&*program).display().to_string();
        }
        out
    };
    let update = Update {
        keep: u.keep.unwrap_or(3),
        wait: Duration::from_secs(u.wait.unwrap_or(600)),
        prepare: command(&u.prepare),
        drain: command(&u.drain),
        backup: command(&u.backup),
        check: command(&u.check),
        resume: command(&u.resume),
    };
    Ok(Config {
        name: file.name,
        path: path.to_path_buf(),
        env: shared,
        processes: in_order(processes)?,
        update,
        before_start: command(&file.start.before),
    })
}

/// Names are used in file names and launchd labels: lower case letters,
/// digits and dashes.
pub fn check_name(what: &str, name: &str) -> Result<(), String> {
    let ok = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if ok {
        Ok(())
    } else {
        Err(format!(
            "{what} {name:?}: use lower case letters, digits and dashes"
        ))
    }
}

/// `~` and `~/…` as the home folder; anything else as written.
fn expand(s: &str, home: &Path) -> String {
    if s == "~" {
        home.display().to_string()
    } else if let Some(rest) = s.strip_prefix("~/") {
        home.join(rest).display().to_string()
    } else {
        s.to_string()
    }
}

/// A table's variables in name order, so the same file always gives the
/// same environment.
fn sorted(env: &HashMap<String, String>, tilde: &dyn Fn(&str) -> String) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = env.iter().map(|(k, v)| (k.clone(), tilde(v))).collect();
    out.sort();
    out
}

/// `NAME=value` lines; blank lines and `#` comments skipped, a leading
/// `export ` allowed, and one pair of quotes around a value removed.
fn env_lines(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").unwrap_or(line);
        let Some((k, v)) = line.split_once('=') else {
            return Err(format!("line {}: expected NAME=value", n + 1));
        };
        let v = v.trim();
        let unquoted = [('"', '"'), ('\'', '\'')]
            .iter()
            .find_map(|(a, b)| v.strip_prefix(*a).and_then(|v| v.strip_suffix(*b)))
            .unwrap_or(v);
        out.push((k.trim().to_string(), unquoted.to_string()));
    }
    Ok(out)
}

/// The processes in an order where each comes after the processes it names, and
/// otherwise in the file's order. A loop is refused, naming its processes.
fn in_order(processes: Vec<Process>) -> Result<Vec<Process>, String> {
    let mut placed: Vec<Process> = Vec::new();
    let mut left = processes;
    while !left.is_empty() {
        let done: HashSet<String> = placed.iter().map(|p| p.name.clone()).collect();
        let Some(i) = left
            .iter()
            .position(|p| p.after.iter().all(|a| done.contains(a)))
        else {
            let names: Vec<&str> = left.iter().map(|p| p.name.as_str()).collect();
            return Err(format!(
                "these processes wait for each other: {}",
                names.join(", ")
            ));
        };
        placed.push(left.remove(i));
    }
    Ok(placed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn config(text: &str) -> Result<Config, String> {
        parse(
            text,
            Path::new("/x/fella.toml"),
            Path::new("/x"),
            Path::new("/home/a"),
        )
    }

    #[test]
    fn processes_start_after_what_they_name() {
        let c = config(
            r#"
            name = "demo"
            env = { MODE = "local" }
            [[process]]
            name = "web"
            run = ["~/bin/web", "--port", "8080"]
            after = ["db", "migrate"]
            ready = "http://127.0.0.1:8080/health"
            env = { MODE = "web" }
            [[process]]
            name = "migrate"
            run = ["migrate"]
            after = ["db"]
            once = true
            [[process]]
            name = "db"
            run = ["db"]
            dir = "data"
            ready = "tcp://127.0.0.1:5432"
            "#,
        )
        .unwrap();
        let order: Vec<&str> = c.processes.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(order, ["db", "migrate", "web"]);
        let web = &c.processes[2];
        assert_eq!(web.program, "/home/a/bin/web");
        assert_eq!(web.dir, PathBuf::from("/x"));
        assert_eq!(c.processes[0].dir, PathBuf::from("/x/data"));
        // The process's own value comes last, so it wins.
        assert_eq!(web.env.last().unwrap(), &("MODE".into(), "web".into()));
        assert_eq!(web.ready_timeout, Duration::from_secs(60));
        let socket = config(
            "name = \"d\"\n[[process]]\nname = \"b\"\nrun = [\"b\"]\nready = \"unix://~/b.sock\"",
        )
        .unwrap();
        assert_eq!(
            socket.processes[0].ready,
            Some(Ready::Unix("/home/a/b.sock".into())),
            "~ after unix:// is the home folder"
        );
    }

    #[test]
    fn mistakes_are_refused_with_what_to_fix() {
        let bad = |t: &str| config(t).unwrap_err();
        assert!(
            bad("name = \"Demo\"\n[[process]]\nname=\"a\"\nrun=[\"x\"]").contains("lower case")
        );
        assert!(bad("name = \"d\"").contains("no [[process]]"));
        assert!(
            bad("name=\"d\"\n[[process]]\nname=\"a\"\nrun=[\"x\"]\nafter=[\"b\"]")
                .contains("no process called b")
        );
        assert!(
            bad("name=\"d\"\n[[process]]\nname=\"a\"\nrun=[\"x\"]\nafter=[\"b\"]\n[[process]]\nname=\"b\"\nrun=[\"x\"]\nafter=[\"a\"]")
                .contains("wait for each other: a, b")
        );
        assert!(
            bad("name=\"d\"\n[[process]]\nname=\"a\"\nrun=[\"x\"]\nonce=true\nready=\"tcp://h:1\"")
                .contains("leave out ready")
        );
        assert!(bad("name=\"d\"\n[[process]]\nname=\"a\"\nrun=[]").contains("run is empty"));
        assert!(
            bad("name=\"d\"\nport=1\n[[process]]\nname=\"a\"\nrun=[\"x\"]")
                .contains("unknown field")
        );
        assert!(
            bad("name=\"d\"\n[[part]]\nname=\"a\"\nrun=[\"x\"]")
                .contains("[[part]] is now [[process]]")
        );
    }

    #[test]
    fn the_update_table_names_commands_and_has_defaults() {
        let c = config(
            r#"
            name = "demo"
            [update]
            keep = 2
            drain = ["~/bin/demo", "drain", "--wait", "10m"]
            backup = ["demo", "backup"]
            check = ["bin/demo", "health"]
            [[process]]
            name = "a"
            run = ["a"]
            "#,
        )
        .unwrap();
        assert_eq!(c.update.keep, 2);
        assert_eq!(c.update.drain[0], "/home/a/bin/demo");
        assert_eq!(c.update.backup, ["demo", "backup"]);
        assert_eq!(
            c.update.check[0], "/x/bin/demo",
            "relative to the file's folder"
        );
        assert!(c.update.resume.is_empty(), "a step left out is skipped");
        assert_eq!(c.update.wait, Duration::from_secs(600));
        let plain = config("name=\"d\"\n[[process]]\nname=\"a\"\nrun=[\"x\"]").unwrap();
        assert_eq!(plain.update.keep, 3);
    }

    #[test]
    fn env_files_are_name_value_lines() {
        let vars = env_lines("# a comment\n\nexport A=1\nB = \"two words\"\nC='x=y'\n").unwrap();
        assert_eq!(
            vars,
            [
                ("A".to_string(), "1".to_string()),
                ("B".into(), "two words".into()),
                ("C".into(), "x=y".into())
            ]
        );
        assert!(env_lines("nothing here").unwrap_err().contains("line 1"));
    }
}
