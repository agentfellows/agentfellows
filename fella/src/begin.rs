//! What a person sees while a system starts: Docker and the model checked
//! first, a line for each process as it comes up, and, when one fails, the
//! end of its log and the command to run next. The supervisor does the
//! starting; this only reads the status file and the logs it writes.

use std::collections::HashMap;
use std::io::{IsTerminal, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::model::NO_KEY;
use crate::paint::{BOLD, GREY, bad, good, note, paint};
use crate::places;
use crate::status::{self, State};

/// Where `fella init` points a system for its local models.
const OLLAMA: &str = "127.0.0.1:11434";

/// Lines of a failed process's log to show.
const LOG_LINES: usize = 8;

/// `fella` and `words` as a person can type them here: with `-c` unless
/// this folder is the system's.
pub fn command(config: &Config, words: &str) -> String {
    let fella = std::env::args().next().unwrap_or("fella".into());
    let here = std::fs::canonicalize("fella.toml").ok();
    if here.is_some() && here == std::fs::canonicalize(&config.path).ok() {
        return format!("{fella} {words}");
    }
    format!("{fella} {words} -c {}", typed(&config.path))
}

/// A path as a person would type it: the home folder as `~`, and quotes
/// around one with a space.
pub fn typed(path: &Path) -> String {
    let whole = path.display().to_string();
    if whole.contains(char::is_whitespace) {
        return format!("\"{whole}\"");
    }
    let home = places::home().display().to_string();
    match whole.strip_prefix(&format!("{home}/")) {
        Some(rest) if !home.is_empty() => format!("~/{rest}"),
        _ => whole,
    }
}

/// Checks what the system needs from this machine before anything starts,
/// so a person is told "Docker is not running" and not that a database
/// failed. Docker is needed; a missing model is only said, as the system
/// starts without it.
pub fn check(config: &Config) -> Result<(), String> {
    let runs = |program: &str| {
        config.processes.iter().any(|p| {
            Path::new(&p.program)
                .file_name()
                .is_some_and(|f| f == program)
        })
    };
    if runs("docker") {
        crate::docker::ready().map_err(|why| {
            format!(
                "{why}\n{}\n\nThen run:  {}\nOr make a system that needs no Docker:  fella init NAME --local",
                crate::docker::advice(),
                command(config, "up")
            )
        })?;
        println!("  {} Docker is running", good());
    }
    let ollama = format!("http://{OLLAMA}");
    if config.processes.iter().any(|p| p.args.contains(&ollama)) {
        println!("  {}", ollama_says(&model(config)));
    }
    let no_key = |p: &crate::config::Process| {
        p.env.iter().any(|(_, v)| v == NO_KEY)
            || p.secrets
                .iter()
                .any(|(name, service)| crate::keystore::read(service, name).is_none())
    };
    if config.processes.iter().any(no_key) {
        println!(
            "  {} Your API key is missing, and agents need it to answer. Add it with  {}",
            note(),
            command(config, "key")
        );
    }
    Ok(())
}

/// A command's output, or a `TimedOut` error when it takes longer.
pub fn output(mut command: Command, limit: Duration) -> std::io::Result<Output> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let deadline = Instant::now() + limit;
    while child.try_wait()?.is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    child.wait_with_output()
}

/// The model applications are told to use, from the `app.env` beside the
/// system file.
fn model(config: &Config) -> String {
    let file = config.path.with_file_name("app.env");
    std::fs::read_to_string(file)
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix("FELLA_MODEL="))
        .unwrap_or_default()
        .to_string()
}

fn ollama_says(model: &str) -> String {
    match ollama_tags() {
        None => format!(
            "{} Ollama is not running. The system starts without it, but agents need it to answer:\n    get it from https://ollama.com, open it, and run  ollama pull {model}",
            note()
        ),
        Some(tags) if model.is_empty() || has_model(&tags, model) => {
            format!("{} Ollama is running {model}", good())
                .trim_end()
                .to_string()
        }
        Some(_) => format!(
            "{} Ollama does not have the model yet. Run  ollama pull {model}",
            note()
        ),
    }
}

/// Ollama's list of models, as the JSON it answers, or nothing when it
/// does not answer.
fn ollama_tags() -> Option<String> {
    let addr: SocketAddr = OLLAMA.parse().ok()?;
    let limit = Duration::from_secs(2);
    let mut stream = TcpStream::connect_timeout(&addr, limit).ok()?;
    stream.set_read_timeout(Some(limit)).ok()?;
    write!(stream, "GET /api/tags HTTP/1.0\r\nHost: {OLLAMA}\r\n\r\n").ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    Some(answer)
}

/// Ollama names a model without a tag as its `latest`.
fn has_model(tags: &str, model: &str) -> bool {
    let whole = if model.contains(':') {
        model.to_string()
    } else {
        format!("{model}:latest")
    };
    tags.contains(&format!("\"{whole}\""))
}

/// Waits for every process that others need to be up, with a line for each
/// as it changes. Returns why when one fails, or after `timeout`.
pub fn wait_until_up(config: &Config, began: u64, timeout: Duration) -> Result<(), String> {
    let live = std::io::stdout().is_terminal();
    let deadline = Instant::now() + timeout;
    let file = places::status_file(&config.name);
    // Each process's state as last shown, and when it first started.
    let mut shown: HashMap<String, (State, u32)> = HashMap::new();
    let mut first: HashMap<String, Instant> = HashMap::new();
    // The system's path is a real one, with no links in it: so must home be.
    let home = std::fs::canonicalize(places::home()).unwrap_or_default();
    let guarded = guarded_folder(&config.path, &home);
    for turn in 0usize.. {
        std::thread::sleep(Duration::from_millis(200));
        let late = Instant::now() > deadline;
        let Some(s) = status::read(&file)?.filter(|s| s.started >= began && !s.ended) else {
            if let Some(folder) = guarded {
                if refused(config, began) {
                    return Err(not_allowed(config, folder));
                }
                // After two seconds: a system already allowed is up sooner.
                if turn == 10 {
                    println!(
                        "  {} macOS may be asking whether fella may use your {folder} folder. Click Allow.",
                        note()
                    );
                }
            }
            if late {
                return Err(format!(
                    "the supervisor did not start. To see why:  {}",
                    command(config, "logs")
                ));
            }
            continue;
        };
        if live {
            // Back to the line's start, and clear it.
            print!("\r\x1b[K");
        }
        let width = s.processes.iter().map(|p| p.name.len()).max().unwrap_or(0);
        for p in &s.processes {
            let now = (p.state, p.restarts);
            if shown.insert(p.name.clone(), now) == Some(now) {
                continue;
            }
            let why = p.note.as_deref().unwrap_or("stopped");
            let name = &p.name;
            match p.state {
                State::Starting => {
                    first.entry(name.clone()).or_insert_with(Instant::now);
                    if !live {
                        println!("  … {name}");
                    }
                }
                state if state.lets_others_start() => {
                    let took = first.get(name).map_or(0, |t| t.elapsed().as_secs());
                    println!(
                        "  {} {name:<width$}  {}",
                        good(),
                        paint(GREY, &format!("{took}s"))
                    );
                }
                State::Restarting => println!("  {} {name:<width$}  {why}", note()),
                State::Failed => println!("  {} {name:<width$}  {why}", bad()),
                _ => {}
            }
        }
        let failed = s
            .processes
            .iter()
            .find(|p| p.state == State::Failed && !p.optional);
        if let Some(p) = failed {
            println!();
            return Err(why_failed(config, &p.name));
        }
        if s.processes
            .iter()
            .all(|p| p.state.lets_others_start() || p.optional && p.state == State::Failed)
        {
            return Ok(());
        }
        if late {
            return Err(format!(
                "not every process is up after {} seconds. To see how each one is:  {}",
                timeout.as_secs(),
                command(config, "status")
            ));
        }
        if live && let Some(p) = s.processes.iter().find(|p| p.state == State::Starting) {
            let spin = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧'][turn % 8];
            let took = first.get(&p.name).map_or(0, |t| t.elapsed().as_secs());
            // After a few seconds, what it says itself, such as Docker's
            // words on an image it is fetching.
            let says = if took < 3 {
                String::new()
            } else {
                log_end(config, &p.name, 1).pop().unwrap_or_default()
            };
            let line = format!("  {spin} {:<width$}  {took}s  {says}", p.name);
            // Shorter than a terminal is wide, so it stays one line.
            print!("{}", line.chars().take(76).collect::<String>());
            let _ = std::io::stdout().flush();
        }
    }
    Ok(())
}

/// The folder of `home` that macOS guards and `path` is in. A program started
/// at login needs the person's word to read these, whatever the terminal may.
fn guarded_folder(path: &Path, home: &Path) -> Option<&'static str> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    [
        ("Documents", "Documents"),
        ("Desktop", "Desktop"),
        ("Downloads", "Downloads"),
        ("Library/Mobile Documents", "iCloud Drive"),
    ]
    .into_iter()
    .find(|(folder, _)| path.starts_with(home.join(folder)))
    .map(|(_, name)| name)
}

/// Whether macOS kept the supervisor started since `began` from reading its
/// system file: the last thing it wrote to its log, since then, says so.
pub fn refused(config: &Config, began: u64) -> bool {
    let log = places::log_dir(&config.name).join("fella.log");
    let written = std::fs::metadata(&log)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
    if written.is_none_or(|t| t.as_secs() < began) {
        return false;
    }
    let bytes = std::fs::read(&log).unwrap_or_default();
    String::from_utf8_lossy(&bytes)
        .lines()
        .next_back()
        .is_some_and(|l| l.contains("fella.toml") && l.contains("Operation not permitted"))
}

fn not_allowed(config: &Config, folder: &str) -> String {
    format!(
        "macOS does not let fella use your {folder} folder, where this system is.

To allow it: open System Settings, Privacy & Security, Files & Folders, and
turn on {folder} under fella. This opens that page:

  open \"x-apple.systempreferences:com.apple.preference.security?Privacy_FilesAndFolders\"

Then run:  {}
Or make a system in a folder macOS does not guard, such as one in your home folder.",
        command(config, "up")
    )
}

fn why_failed(config: &Config, process: &str) -> String {
    let mut why = format!("{process} did not start.");
    let end = log_end(config, process, LOG_LINES);
    if !end.is_empty() {
        why += " Its log ends with:\n\n";
        for line in end {
            why += &format!("    {line}\n");
        }
        why += "\n";
    } else {
        why += "\n\n";
    }
    why + &format!(
        "To see all of it:  {}\nOnce it is fixed:  {}",
        command(config, &format!("logs {process}")),
        command(config, "up")
    )
}

/// The last lines a process wrote since it was last started.
fn log_end(config: &Config, process: &str, lines: usize) -> Vec<String> {
    let path = places::log_dir(&config.name).join(format!("{process}.log"));
    let bytes = std::fs::read(path).unwrap_or_default();
    end_of(&String::from_utf8_lossy(&bytes), lines)
}

fn end_of(log: &str, lines: usize) -> Vec<String> {
    // The supervisor writes such a line before each start.
    let last = log.rsplit("--- fella: starting ").next().unwrap_or(log);
    let said: Vec<String> = last
        .lines()
        .skip(1)
        .map(|l| l.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|l| !l.trim().is_empty())
        .collect();
    said[said.len().saturating_sub(lines)..].to_vec()
}

/// What a person can do once the system is up.
pub fn next_steps(config: &Config, at_login: bool) {
    let again = if at_login {
        " It starts again each time you log in."
    } else {
        " Ctrl-C stops it."
    };
    println!(
        "\n{}{again}\n",
        paint(BOLD, &format!("{} is running.", config.name))
    );
    // An AgentFellows system has a console; another system may not.
    let console = config.processes.iter().find_map(|p| {
        let serves = Path::new(&p.program).file_name()? == "fella-server"
            && p.args.first().is_some_and(|a| a == "serve");
        let (_, origin) = p.env.iter().find(|(k, _)| k == "FELLA_ORIGIN")?;
        serves.then_some(origin)
    });
    if let Some(origin) = console {
        println!(
            "  Join the console  {}",
            command(config, "invite \"Your name\"")
        );
        println!("  Open it again at  {origin}");
    }
    if at_login {
        println!("  Stop the system   {}", command(config, "down"));
    }
    println!();
}

/// What to say when a command finds no system file in this folder.
pub fn no_system_here(words: &str) -> String {
    let mut known: Vec<std::path::PathBuf> = places::state_dir("x")
        .parent()
        .and_then(|dir| std::fs::read_dir(dir).ok())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| status::read(&d.path().join("status.json")).ok()?)
        .map(|s| std::path::PathBuf::from(s.config))
        .filter(|c| c.exists())
        .collect();
    known.sort();
    if known.is_empty() {
        return "there is no fella.toml in this folder.\nGo to your system's folder first, or name it with -c FOLDER. To make a new system:  fella init".into();
    }
    let mut out = String::from("there is no fella.toml in this folder. Did you mean:\n");
    for c in known {
        let folder = c.parent().unwrap_or(&c);
        out += &format!("\n  fella {words} -c {}", typed(folder));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_logs_end_is_what_the_last_start_said() {
        let log = "--- fella: starting db (start 1) ---\nold\n--- fella: starting db (start 2) ---\n\x1b[2Kone\n\ntwo\nthree\n";
        assert_eq!(end_of(log, 2), ["two", "three"]);
        assert_eq!(end_of(log, 9), ["[2Kone", "two", "three"]);
        assert!(end_of("", 3).is_empty());
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn the_folders_macos_guards_are_known() {
        let of = |path: &str| guarded_folder(Path::new(path), Path::new("/Users/ada"));
        assert_eq!(
            of("/Users/ada/Documents/my-desk/fella.toml"),
            Some("Documents")
        );
        assert_eq!(of("/Users/ada/DocumentsOld/fella.toml"), None);
        assert_eq!(of("/Users/ada/work/Documents/fella.toml"), None);
    }

    #[test]
    fn a_model_is_found_by_its_whole_name() {
        let tags = r#"{"models":[{"name":"qwen2.5:7b"},{"name":"qwen3:latest"}]}"#;
        assert!(has_model(tags, "qwen2.5:7b") && has_model(tags, "qwen3"));
        assert!(!has_model(tags, "qwen2.5") && !has_model(tags, "qwen2.5:14b"));
    }

    #[test]
    fn a_command_that_hangs_is_ended() {
        let mut sleep = Command::new("sleep");
        sleep.arg("30");
        let e = output(sleep, Duration::from_millis(100)).unwrap_err();
        assert_eq!(e.kind(), std::io::ErrorKind::TimedOut);
    }
}
