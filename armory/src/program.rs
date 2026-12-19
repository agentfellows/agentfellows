//! MCP servers that are programs (RFC 0018): a command that speaks MCP
//! over its standard input and output, started on this machine under
//! macOS's sandbox.
//!
//! The program that starts one holds keys, so a program it starts plainly
//! would run as the same user and could read them or ask for them. Each
//! program therefore runs under a Seatbelt profile ([`profile`]) that
//! denies the user's home except the folders a person gave it, every path
//! the caller names as never to be reached, writes outside its own home
//! and the folders it may change, the Keychain, and the network unless a
//! person turned it on, and then still this machine's own addresses and
//! Unix sockets. Its environment is cleared: only `PATH`, its own `HOME`
//! and `TMPDIR`, and the values a person gave it.
//!
//! A command run through a package runner (`npx`, `uvx`, `bunx`, `pnpm
//! dlx`) must name an exact version ([`check`]), so the code that runs is
//! the code a person chose. Every answer is a stranger's words.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

use crate::mcp::{self, MAX_BYTES, MAX_PAGES, MAX_TOOLS, Tool};

/// Where macOS keeps its sandbox's command.
pub const SANDBOX_EXEC: &str = "/usr/bin/sandbox-exec";

/// The directories a program's `PATH` always has, after the one its
/// command is in.
const SYSTEM_PATH: &[&str] = &["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"];

/// How long a program has to answer `initialize`, which for a package
/// runner includes downloading it the first time.
const START: Duration = Duration::from_secs(120);

/// How long one request may take.
const REQUEST: Duration = Duration::from_secs(120);

/// The most bytes of a program's errors kept, its last ones.
const ERRORS_KEPT: usize = 8 * 1024;

/// A program as a person added it.
#[derive(Clone, Default, PartialEq)]
pub struct Program {
    /// The command and its arguments, such as `npx`, `-y`,
    /// `@modelcontextprotocol/server-filesystem@2.2.0`, `/Users/me/Brand`.
    pub command: Vec<String>,
    /// Environment variables a person gave it, such as `GITHUB_TOKEN`;
    /// values may be keys, so they are never shown.
    pub env: BTreeMap<String, String>,
    /// Folders it may read.
    pub read: Vec<PathBuf>,
    /// Folders it may read and change.
    pub change: Vec<PathBuf>,
    /// Whether it may reach the internet.
    pub network: bool,
}

impl std::fmt::Debug for Program {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Program")
            .field("command", &self.command)
            .field("env", &self.env.keys().collect::<Vec<_>>())
            .field("read", &self.read)
            .field("change", &self.change)
            .field("network", &self.network)
            .finish()
    }
}

/// Where a program runs, as the program starting it decides.
#[derive(Clone, Debug, PartialEq)]
pub struct Confine {
    /// The user's home, denied except the folders given.
    pub user_home: PathBuf,
    /// The program's own home, made if missing, and the only place it may
    /// write besides the folders it may change.
    pub home: PathBuf,
    /// Paths it may never reach, even inside a folder it was given: the
    /// keys, the socket the keys are asked for on, the databases.
    pub never: Vec<PathBuf>,
}

/// The runners that fetch a package by name, with the arguments of
/// theirs that take a value, so the package is the first other argument.
const RUNNERS: &[(&str, &[&str])] = &[
    ("npx", &["-p", "--package", "-c", "--call"]),
    ("bunx", &["-p", "--package"]),
    (
        "uvx",
        &[
            "--from",
            "--with",
            "--python",
            "-p",
            "--index",
            "--index-url",
        ],
    ),
];

/// Refuses a program that cannot be run as given: no command, a folder
/// that is not a plain absolute path, an environment variable a program
/// must not be given, or a package runner's package without an exact
/// version.
pub fn check(p: &Program) -> Result<(), String> {
    let Some(first) = p.command.first().filter(|c| !c.trim().is_empty()) else {
        return Err("a program needs a command".into());
    };
    for folder in p.read.iter().chain(&p.change) {
        let plain = folder.is_absolute()
            && folder
                .components()
                .all(|c| matches!(c, Component::RootDir | Component::Normal(_)));
        if !plain {
            return Err(format!(
                "{} is not a folder's full path: give it from / with no `..`",
                folder.display()
            ));
        }
    }
    for name in p.env.keys() {
        let ok = !name.is_empty()
            && name
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && !name.starts_with(|c: char| c.is_ascii_digit());
        if !ok {
            return Err(format!("{name} is not an environment variable's name"));
        }
        if ["PATH", "HOME", "TMPDIR"].contains(&name.as_str())
            || name.starts_with("DYLD_")
            || name.starts_with("LD_")
        {
            return Err(format!("{name} is set by the sandbox, not by a person"));
        }
    }
    let runner = Path::new(first)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(first);
    let args: &[String] = if runner == "pnpm" {
        match p.command.get(1).map(String::as_str) {
            Some("dlx") => &p.command[2..],
            _ => return Ok(()),
        }
    } else {
        &p.command[1..]
    };
    let takes_value: &[&str] = match RUNNERS.iter().find(|(r, _)| *r == runner) {
        Some((_, t)) => t,
        None if runner == "pnpm" => &["--package"],
        None => return Ok(()),
    };
    let mut packages = Vec::new();
    let mut positional = None;
    let mut named = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if let Some((flag, value)) = a.split_once('=')
            && takes_value.contains(&flag)
        {
            if is_package_flag(flag) {
                named |= flag != "--with";
                packages.push(value.to_string());
            }
            continue;
        }
        if takes_value.contains(&a.as_str()) {
            if let Some(v) = it.next()
                && is_package_flag(a)
            {
                named |= a != "--with";
                packages.push(v.clone());
            }
            continue;
        }
        if a.starts_with('-') {
            continue;
        }
        positional = Some(a.clone());
        break;
    }
    // A package named by `--from` or `--package` is what runs, and the
    // first other argument is the command in it; `--with` adds one.
    if !named {
        packages.extend(positional);
    }
    if packages.is_empty() {
        return Err(format!("{runner} is given no package to run"));
    }
    for package in packages {
        if !pinned(runner, &package) {
            return Err(format!(
                "{package} has no exact version: name one, such as {}",
                example(runner, &package)
            ));
        }
    }
    Ok(())
}

fn is_package_flag(flag: &str) -> bool {
    matches!(flag, "-p" | "--package" | "--from" | "--with")
}

/// Whether `package` names one exact version: `name@1.2.3` for npm's
/// runners, `name==1.2.3` for uv's.
fn pinned(runner: &str, package: &str) -> bool {
    let version = if runner == "uvx" {
        match package.split_once("==") {
            Some((name, v)) if !name.is_empty() => v,
            _ => return false,
        }
    } else {
        // A scoped name starts with `@`, so its version is after the
        // second.
        let at = package
            .char_indices()
            .skip(1)
            .find(|(_, c)| *c == '@')
            .map(|(i, _)| i);
        match at {
            Some(i) => &package[i + 1..],
            None => return false,
        }
    };
    let mut parts = version.split(['.', '-', '+']);
    let numbers = parts.by_ref().take(3).collect::<Vec<_>>();
    numbers.len() == 3
        && numbers
            .iter()
            .all(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
}

fn example(runner: &str, package: &str) -> String {
    if runner == "uvx" {
        format!("{package}==1.2.3")
    } else {
        format!("{package}@1.2.3")
    }
}

/// The Seatbelt profile `p` runs under, with every path already resolved
/// to the one the kernel sees (`/tmp` is `/private/tmp`). Later rules win
/// over earlier ones, so the paths never to be reached come last.
pub fn profile(p: &Program, c: &Confine, installed_in: &Path) -> String {
    let path = |p: &Path| quote(&p.to_string_lossy());
    let mut s = String::from("(version 1)\n(allow default)\n");
    // Nothing of the user's, and no writes, but what is given below.
    s.push_str(&format!(
        "(deny file-read* file-write* (subpath {}))\n",
        path(&c.user_home)
    ));
    s.push_str("(deny file-write*)\n");
    s.push_str(
        "(allow file-write* (literal \"/dev/null\") (literal \"/dev/zero\") (literal \"/dev/tty\") (literal \"/dev/dtracehelper\"))\n",
    );
    // The command's own installation, which may be inside the home, as a
    // version manager's is.
    s.push_str(&format!(
        "(allow file-read* (subpath {}))\n",
        path(installed_in)
    ));
    for f in &p.read {
        s.push_str(&format!("(allow file-read* (subpath {}))\n", path(f)));
    }
    for f in p.change.iter().chain(std::iter::once(&c.home)) {
        s.push_str(&format!(
            "(allow file-read* file-write* (subpath {}))\n",
            path(f)
        ));
    }
    // The folders above each one given, by name alone, so a program can
    // find its way to them as resolving a path does; not their contents.
    let mut above: Vec<&Path> = Vec::new();
    let given = p.read.iter().chain(&p.change).map(PathBuf::as_path);
    for f in given.chain([c.home.as_path(), installed_in]) {
        for a in f.ancestors().skip(1) {
            if !above.contains(&a) {
                above.push(a);
            }
        }
    }
    above.sort();
    for a in above {
        s.push_str(&format!(
            "(allow file-read-metadata (literal {}))\n",
            path(a)
        ));
    }
    // The Keychain, through its service and its files.
    s.push_str(
        "(deny mach-lookup (global-name \"com.apple.SecurityServer\") (global-name \"com.apple.securityd\") (global-name \"com.apple.securityd.xpc\"))\n",
    );
    s.push_str("(deny file-read* file-write* (subpath \"/Library/Keychains\"))\n");
    if p.network {
        // The internet, but not this machine: its databases, its servers
        // and its Unix sockets.
        s.push_str("(deny network-outbound (remote ip \"localhost:*\"))\n");
        s.push_str("(deny network-outbound (remote unix-socket))\n");
        // Names are resolved by the system's resolver, over its socket.
        s.push_str("(allow network-outbound (literal \"/private/var/run/mDNSResponder\"))\n");
        s.push_str("(deny network-bind)\n");
    } else {
        s.push_str("(deny network*)\n");
    }
    for n in &c.never {
        s.push_str(&format!(
            "(deny file-read* file-write* (subpath {}))\n",
            path(n)
        ));
    }
    s
}

/// A string as Seatbelt's profile language writes it.
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for ch in s.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

/// The path the kernel sees for `p`, or `p` when it does not exist yet.
fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// `command` found on `PATH`, or as given when it is a path.
fn find(command: &str, path: &str) -> Option<PathBuf> {
    if command.contains('/') {
        let p = PathBuf::from(command);
        return p.is_file().then_some(p);
    }
    std::env::split_paths(path)
        .map(|d| d.join(command))
        .find(|p| p.is_file())
}

/// The folder a command is installed in: the one above its `bin`, as
/// `…/node/26` for `…/node/26/bin/npx`, else its own folder.
fn installation(command: &Path) -> PathBuf {
    let dir = command.parent().unwrap_or(Path::new("/"));
    match (dir.file_name(), dir.parent()) {
        (Some(name), Some(up)) if name == "bin" && up != Path::new("/") => up.to_path_buf(),
        _ => dir.to_path_buf(),
    }
}

/// A program started under its profile, spoken to over its input and
/// output. Dropping it kills it.
pub struct Running {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    errors: std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    next: u64,
}

impl Running {
    /// Checks `p`, starts it under its profile with a clean environment,
    /// and initializes it. `search` is the `PATH` its command is looked
    /// for on, the starting program's own.
    pub async fn start(p: &Program, c: &Confine, search: &str) -> Result<Running, String> {
        check(p)?;
        if !Path::new(SANDBOX_EXEC).exists() {
            return Err(
                "this machine has no sandbox for programs: macOS's sandbox-exec is needed".into(),
            );
        }
        let command = find(&p.command[0], search)
            .ok_or_else(|| format!("{} is not installed on this machine", p.command[0]))?;
        std::fs::create_dir_all(c.home.join("tmp"))
            .map_err(|e| format!("the program's home {}: {e}", c.home.display()))?;
        let command = real(&command);
        let resolved = Program {
            read: p.read.iter().map(|f| real(f)).collect(),
            change: p.change.iter().map(|f| real(f)).collect(),
            ..p.clone()
        };
        let confine = Confine {
            user_home: real(&c.user_home),
            home: real(&c.home),
            never: c.never.iter().map(|n| real(n)).collect(),
        };
        let profile = profile(&resolved, &confine, &installation(&command));
        let mut path = vec![command.parent().unwrap_or(Path::new("/")).to_path_buf()];
        path.extend(SYSTEM_PATH.iter().map(PathBuf::from));
        let path = std::env::join_paths(path).map_err(|e| e.to_string())?;

        let mut cmd = Command::new(SANDBOX_EXEC);
        cmd.arg("-p")
            .arg(&profile)
            .arg(&command)
            .args(&p.command[1..])
            .env_clear()
            .env("PATH", path)
            .env("HOME", &confine.home)
            .env("TMPDIR", confine.home.join("tmp"))
            .envs(&p.env)
            .current_dir(&confine.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("starting {}: {e}", p.command[0]))?;
        let stdin = child.stdin.take().ok_or("the program has no input")?;
        let stdout = BufReader::new(child.stdout.take().ok_or("the program has no output")?);
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        if let Some(mut stderr) = child.stderr.take() {
            let kept = errors.clone();
            tokio::spawn(async move {
                let mut buf = [0u8; 4096];
                while let Ok(n) = stderr.read(&mut buf).await {
                    if n == 0 {
                        break;
                    }
                    let mut k = kept.lock().unwrap_or_else(|e| e.into_inner());
                    k.extend_from_slice(&buf[..n]);
                    let over = k.len().saturating_sub(ERRORS_KEPT);
                    k.drain(..over);
                }
            });
        }
        let mut running = Running {
            child,
            stdin,
            stdout,
            errors,
            next: 1,
        };
        let init = mcp::initialize(0);
        running.send(&init).await?;
        running.answer(0, START).await?;
        running
            .send(&json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
            .await?;
        Ok(running)
    }

    /// The program's tools, every page of them, at most [`MAX_TOOLS`] and
    /// [`MAX_PAGES`] pages: a program's words are a stranger's, and it
    /// may send a cursor forever.
    pub async fn tools(&mut self) -> Result<Vec<Tool>, String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..MAX_PAGES {
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let page = self.call_method("tools/list", params).await?;
            for t in page["tools"].as_array().into_iter().flatten() {
                // A tool kept for the server's screens is no agent's.
                if !mcp::for_model(t) {
                    continue;
                }
                if out.len() == MAX_TOOLS {
                    return Ok(out);
                }
                out.push(mcp::tool_of(t)?);
            }
            cursor = page["nextCursor"].as_str().map(String::from);
            if cursor.is_none() {
                break;
            }
        }
        Ok(out)
    }

    /// Calls the program's tool `name` with `arguments`: its structured
    /// answer, or its text as `{ "text": ... }`.
    pub async fn call(&mut self, name: &str, arguments: &Value) -> Result<Value, String> {
        let result = self
            .call_method(
                "tools/call",
                json!({ "name": name, "arguments": arguments }),
            )
            .await?;
        mcp::answer_of(name, &result)
    }

    /// The last of what the program wrote to its errors, for its log.
    pub fn errors(&self) -> String {
        let k = self.errors.lock().unwrap_or_else(|e| e.into_inner());
        String::from_utf8_lossy(&k).into_owned()
    }

    /// Stops the program.
    pub async fn stop(mut self) {
        let _ = self.child.kill().await;
    }

    async fn call_method(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next;
        self.next += 1;
        self.send(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
            .await?;
        self.answer(id, REQUEST).await
    }

    async fn send(&mut self, message: &Value) -> Result<(), String> {
        let mut line = serde_json::to_vec(message).map_err(|e| e.to_string())?;
        line.push(b'\n');
        let wrote = async {
            self.stdin.write_all(&line).await?;
            self.stdin.flush().await
        };
        wrote.await.map_err(|e| self.stopped(&e.to_string()))
    }

    /// The answer to request `id`. A notification is skipped; a request
    /// of the program's own is told it is not supported.
    async fn answer(&mut self, id: u64, within: Duration) -> Result<Value, String> {
        let read = async {
            loop {
                let line = self.line().await?;
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    continue;
                };
                if message.get("method").is_some() {
                    if let Some(theirs) = message.get("id") {
                        let refuse = json!({
                            "jsonrpc": "2.0", "id": theirs,
                            "error": { "code": -32601, "message": "not supported" },
                        });
                        self.send(&refuse).await?;
                    }
                    continue;
                }
                if message["id"] != json!(id) {
                    continue;
                }
                if let Some(e) = message.get("error") {
                    let words = e["message"].as_str().unwrap_or("an error");
                    return Err(format!("the program refused: {words}"));
                }
                return Ok(message["result"].clone());
            }
        };
        tokio::time::timeout(within, read)
            .await
            .map_err(|_| self.stopped("it did not answer in time"))?
    }

    /// One line of the program's output, at most [`MAX_BYTES`].
    async fn line(&mut self) -> Result<String, String> {
        let mut buf = Vec::new();
        let n = (&mut self.stdout)
            .take(MAX_BYTES as u64 + 1)
            .read_until(b'\n', &mut buf)
            .await
            .map_err(|e| self.stopped(&e.to_string()))?;
        if n == 0 {
            return Err(self.stopped("it ended"));
        }
        if buf.len() > MAX_BYTES {
            return Err(format!("the program's answer is over {MAX_BYTES} bytes"));
        }
        Ok(String::from_utf8_lossy(&buf).into_owned())
    }

    /// Why the program cannot be spoken to, with its last errors.
    fn stopped(&self, why: &str) -> String {
        let errors = self.errors();
        let errors = errors.trim();
        if errors.is_empty() {
            format!("the program stopped: {why}")
        } else {
            format!("the program stopped: {why}; it said: {errors}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn program(command: &[&str]) -> Program {
        Program {
            command: command.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn a_package_runner_must_name_an_exact_version() {
        for ok in [
            &[
                "npx",
                "-y",
                "@modelcontextprotocol/server-filesystem@2.2.0",
                "/x",
            ][..],
            &["npx", "some-server@1.0.0"],
            &["uvx", "mcp-server-git==0.6.2", "--repository", "/x"],
            &["uvx", "--from", "mcp-server-git==0.6.2", "mcp-server-git"],
            &["pnpm", "dlx", "a-server@3.1.4-beta.1"],
            &["/usr/local/bin/my-server", "--stdio"],
            &["python3", "server.py"],
        ] {
            assert_eq!(check(&program(ok)), Ok(()), "{ok:?}");
        }
        for bad in [
            &["npx", "-y", "@modelcontextprotocol/server-filesystem"][..],
            &["npx", "@modelcontextprotocol/server-filesystem@latest"],
            &["npx", "some-server@1"],
            &["uvx", "mcp-server-git"],
            &["uvx", "mcp-server-git>=0.6"],
            &["uvx", "--from", "mcp-server-git", "mcp-server-git"],
            &["uvx", "--with", "extra==1.0.0", "mcp-server-git"],
            &["npx", "-y"],
            &[""],
        ] {
            assert!(check(&program(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn folders_and_names_are_plain() {
        let mut p = program(&["server"]);
        p.read = vec!["relative/folder".into()];
        assert!(check(&p).is_err());
        p.read = vec!["/Users/me/../other".into()];
        assert!(check(&p).is_err());
        p.read = vec!["/Users/me/Brand".into()];
        assert_eq!(check(&p), Ok(()));
        for name in ["PATH", "DYLD_INSERT_LIBRARIES", "lower", "1ABC", "HOME"] {
            let mut p = program(&["server"]);
            p.env.insert(name.into(), "x".into());
            assert!(check(&p).is_err(), "{name}");
        }
    }

    #[test]
    fn a_profile_denies_what_is_never_to_be_reached_last() {
        let p = Program {
            command: vec!["server".into()],
            read: vec!["/Users/me/Brand".into()],
            network: true,
            ..Default::default()
        };
        let c = Confine {
            user_home: "/Users/me".into(),
            home: "/var/programs/brand/home".into(),
            never: vec!["/Users/me/Library/fella".into()],
        };
        let s = profile(&p, &c, Path::new("/opt/homebrew"));
        assert!(s.contains("(deny file-read* file-write* (subpath \"/Users/me\"))"));
        assert!(s.contains("(allow file-read* (subpath \"/Users/me/Brand\"))"));
        assert!(s.contains("(allow file-read-metadata (literal \"/Users/me\"))"));
        assert!(!s.contains("(allow file-read-metadata (literal \"/Users/me/Brand\"))"));
        assert!(s.contains("(deny network-outbound (remote unix-socket))"));
        assert!(!s.contains("(deny network*)"));
        assert!(
            s.trim_end()
                .ends_with("(deny file-read* file-write* (subpath \"/Users/me/Library/fella\"))")
        );
        assert_eq!(quote("a\"b\\c"), "\"a\\\"b\\\\c\"");
    }

    #[test]
    fn a_commands_installation_is_the_folder_above_its_bin() {
        assert_eq!(
            installation(Path::new(
                "/Users/me/.local/share/mise/installs/node/26/bin/npx"
            )),
            PathBuf::from("/Users/me/.local/share/mise/installs/node/26")
        );
        assert_eq!(
            installation(Path::new("/usr/bin/python3")),
            PathBuf::from("/usr")
        );
        assert_eq!(installation(Path::new("/bin/sh")), PathBuf::from("/bin"));
        assert_eq!(installation(Path::new("/x/server")), PathBuf::from("/x"));
    }
}
