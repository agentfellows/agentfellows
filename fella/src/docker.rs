//! What a system's database runs in: Docker, or, for a person without it, a
//! Postgres on this machine. Coding agents' sandboxes always need Docker: a
//! system without it runs every other kind of agent.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::ask;
use crate::begin::output;

const LIMIT: Duration = Duration::from_secs(20);

/// The Postgres a system is made for, as its Docker image is.
const POSTGRES: u32 = 18;

/// Where a new system's database runs.
#[derive(Debug, Clone, PartialEq)]
pub enum Database {
    Docker,
    /// On this machine, with the programs in this folder.
    Local(PathBuf),
}

/// Whether Docker can be used now; otherwise what is wrong.
pub fn ready() -> Result<(), String> {
    let mut version = Command::new("docker");
    version.args(["version", "--format", "{{.Server.Version}}"]);
    match output(version, LIMIT) {
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Err("Docker is not installed.".into());
        }
        Err(e) if e.kind() == ErrorKind::TimedOut => {
            return Err("Docker does not answer. It may still be starting.".into());
        }
        Err(e) => return Err(format!("docker: {e}")),
        Ok(out) if !out.status.success() => {
            if String::from_utf8_lossy(&out.stderr).contains("permission denied") {
                return Err("Docker is running, but you are not allowed to use it. Run `sudo usermod -aG docker $USER`, then log out and in again.".into());
            }
            return Err("Docker is not running.".into());
        }
        Ok(_) => {}
    }
    let mut compose = Command::new("docker");
    compose.args(["compose", "version"]);
    match output(compose, LIMIT) {
        Ok(out) if out.status.success() => Ok(()),
        _ => Err("Docker is running, but its `docker compose` command is missing.".into()),
    }
}

/// Where a new system's database goes: Docker when it is there. When it is
/// not, the person chooses; with nobody to ask, it is Docker, and `fella up`
/// says what is missing.
pub fn choose() -> Result<Database, String> {
    let Err(problem) = ready() else {
        return Ok(Database::Docker);
    };
    if !ask::in_terminal() {
        return Ok(Database::Docker);
    }
    let options = [
        (
            "Without Docker, on this computer",
            "Agents can talk, use your tools and ask for approval.\nCoding agents, which work with files and a shell, need Docker.",
        ),
        (
            "With Docker",
            "Runs every agent. Install or open Docker before you start the system.",
        ),
    ];
    match ask::choose(&format!("{problem} How should your system run?"), &options)? {
        0 => local(),
        _ => Ok(Database::Docker),
    }
}

/// The Postgres on this machine. On a Mac with Homebrew it is installed if
/// it is missing, after asking.
pub fn local() -> Result<Database, String> {
    if let Some(found) = postgres() {
        return Ok(Database::Local(found));
    }
    let brew = ["install", "postgresql@18"];
    if ask::in_terminal() && has_brew() && {
        ask::heading(
            "Postgres 18, the database, is not installed.",
            &["Homebrew can install it now. It takes a few minutes."],
        );
        ask::yes_unless_no("Install it?")?
    } {
        println!("\n$ brew {}", brew.join(" "));
        let done = Command::new("brew")
            .args(brew)
            .status()
            .map_err(|e| format!("brew: {e}"))?;
        if done.success()
            && let Some(found) = postgres()
        {
            println!();
            return Ok(Database::Local(found));
        }
        return Err("Postgres 18 could not be installed; what Homebrew said is above.".into());
    }
    let how = if cfg!(target_os = "macos") {
        "with Homebrew (https://brew.sh):  brew install postgresql@18"
    } else {
        "as https://www.postgresql.org/download/linux/ shows"
    };
    Err(format!(
        "a system without Docker needs Postgres {POSTGRES}. Install it {how}\nThen run `fella init` again."
    ))
}

fn has_brew() -> bool {
    let mut version = Command::new("brew");
    version.arg("--version");
    output(version, LIMIT).is_ok_and(|out| out.status.success())
}

/// The folder of a Postgres 18 on this machine: where Homebrew and Linux's
/// packages put it, then the `PATH`.
fn postgres() -> Option<PathBuf> {
    let usual = [
        "/opt/homebrew/opt/postgresql@18/bin",
        "/home/linuxbrew/.linuxbrew/opt/postgresql@18/bin",
        "/usr/lib/postgresql/18/bin",
        "/usr/pgsql-18/bin",
    ];
    let path = std::env::var_os("PATH").unwrap_or_default();
    usual
        .iter()
        .map(PathBuf::from)
        .chain(std::env::split_paths(&path))
        .find(|dir| is_postgres(dir))
}

fn is_postgres(dir: &Path) -> bool {
    let whole = ["postgres", "initdb", "psql", "pg_isready"]
        .iter()
        .all(|p| dir.join(p).is_file());
    if !whole {
        return false;
    }
    let mut version = Command::new(dir.join("postgres"));
    version.arg("--version");
    output(version, LIMIT)
        .is_ok_and(|out| major(&String::from_utf8_lossy(&out.stdout)) == Some(POSTGRES))
}

/// The first number in `postgres (PostgreSQL) 18.6 (Homebrew)`.
fn major(version: &str) -> Option<u32> {
    let number = version.split(") ").nth(1)?;
    let end = number.find(|c: char| !c.is_ascii_digit());
    number[..end.unwrap_or(number.len())].parse().ok()
}

/// How a person puts a missing Docker right.
pub fn advice() -> &'static str {
    if cfg!(target_os = "macos") {
        "Open Docker, or install it: https://docs.docker.com/get-started/get-docker/"
    } else {
        "Start it with `sudo systemctl start docker`, or install it: https://docs.docker.com/engine/install/"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_postgres_says_its_version_in_several_ways() {
        assert_eq!(major("postgres (PostgreSQL) 18.6 (Homebrew)\n"), Some(18));
        assert_eq!(
            major("postgres (PostgreSQL) 18.7 (Debian 18.7-1)"),
            Some(18)
        );
        assert_eq!(major("postgres (PostgreSQL) 19beta1"), Some(19));
        assert_eq!(major("something else"), None);
    }
}
