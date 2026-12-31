//! The operating system's own store for keys: the Keychain on macOS, and on
//! Linux the desktop's keyring, through `secret-tool`. Keys there are
//! encrypted on disk, and are in no file that could be copied or committed.
//! Where there is no store, as on a Linux server, a key comes from an
//! environment variable: fella never writes one to a file.
//!
//! Each is reached through the system's own program, not from fella itself:
//! macOS knows a program by its exact build, and would ask the person again
//! after every update, for a system that starts with nobody there to answer.
//! So any program the person runs could ask for the key too, as it could
//! read a file of theirs. The MCP programs that agents use cannot: their
//! sandbox denies the Keychain (control-plane RFC 0018).

use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::begin::output;

/// Longer than it takes, and an end when a keyring waits for an answer
/// nobody will give.
const LIMIT: Duration = Duration::from_secs(20);

const MAC: bool = cfg!(target_os = "macos");

/// The store as a person knows it.
pub fn name() -> &'static str {
    if MAC {
        "your Mac's Keychain"
    } else {
        "your desktop's keyring"
    }
}

/// Whether there is a store. A Linux server has none.
pub fn available() -> bool {
    if MAC {
        let mut default = Command::new("security");
        default.arg("default-keychain");
        return output(default, LIMIT).is_ok_and(|out| out.status.success());
    }
    // It says nothing when it looked and found nothing, and complains when
    // there is no keyring to look in.
    output(lookup("fella", "none"), LIMIT).is_ok_and(|out| out.stderr.is_empty())
}

fn lookup(service: &str, account: &str) -> Command {
    let mut command;
    if MAC {
        command = Command::new("security");
        command.args(["find-generic-password", "-s", service, "-a", account, "-w"]);
    } else {
        command = Command::new("secret-tool");
        command.args(["lookup", "service", service, "account", account]);
    }
    command
}

/// The key a process is given as the variable `name`: from fella's own
/// environment when it is set there, else from the store.
pub fn find(service: &str, name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .filter(|key| !key.is_empty())
        .or_else(|| read(service, name))
}

/// The key kept for `account` under `service`, if there is one that can be
/// read now.
pub fn read(service: &str, account: &str) -> Option<String> {
    let out = output(lookup(service, account), LIMIT).ok()?;
    let key = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (out.status.success() && !key.is_empty()).then_some(key)
}

/// Keeps `key`, in place of one already there. The key is given through the
/// program's input: its arguments show in the list of running programs.
/// `key` must be `model::plain`, as it is written between quotes.
pub fn save(service: &str, account: &str, key: &str) -> Result<(), String> {
    let (mut command, input) = if MAC {
        let mut command = Command::new("security");
        command.arg("-i");
        let line =
            format!("add-generic-password -U -s \"{service}\" -a \"{account}\" -w \"{key}\"\n");
        (command, line)
    } else {
        let mut command = Command::new("secret-tool");
        command.args(["store", "--label", service, "service", service]);
        command.args(["account", account]);
        (command, key.to_string())
    };
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    // Taken out, so the input ends when it is dropped.
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(input.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    child.wait().map_err(|e| e.to_string())?;
    // `security -i` ends well whatever its commands did, so it is read back.
    if read(service, account).as_deref() == Some(key) {
        Ok(())
    } else {
        Err(format!("{} did not keep the key", name()))
    }
}

/// Removes a key. One that is not there is no error.
pub fn forget(service: &str, account: &str) {
    let mut command;
    if MAC {
        command = Command::new("security");
        command.args(["delete-generic-password", "-s", service, "-a", account]);
    } else {
        command = Command::new("secret-tool");
        command.args(["clear", "service", service, "account", account]);
    }
    let _ = output(command, LIMIT);
}
