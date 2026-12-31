//! What a new person meets first: `fella init` with no folder named, and the
//! commands typed in the wrong folder. No Docker is needed: `init` only
//! writes files.

use std::path::{Path, PathBuf};
use std::process::Command;

/// A folder of its own, removed when the test ends. In `/tmp`, as the
/// broker's socket needs a short path.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = PathBuf::from(format!("/tmp/ff-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        // `init` looks for the programs it names on the PATH.
        for program in ["fella-server", "fella-broker", "aw"] {
            std::fs::write(dir.join("bin").join(program), "").unwrap();
        }
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Runs `fella` in `at`; whether it went well, and all it said.
fn fella(root: &Path, at: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_fella"))
        .args(args)
        .current_dir(at)
        .env_remove("FELLA_CONFIG")
        .env("FELLA_HOME", root.join("home"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .output()
        .unwrap();
    let said = [out.stdout, out.stderr].concat();
    (out.status.success(), String::from_utf8(said).unwrap())
}

#[test]
fn a_new_system_goes_in_the_folder_the_person_is_in() {
    let root = Scratch::new("init");
    let (ok, said) = fella(&root.0, &root.0, &["init"]);
    assert!(ok, "{said}");
    assert!(root.0.join("my-desk/fella.toml").exists());
    assert!(said.contains("cd my-desk"), "{said}");
}

#[test]
fn a_command_in_the_wrong_folder_says_where_to_go() {
    let root = Scratch::new("wrong");
    let (ok, said) = fella(&root.0, &root.0, &["logs", "postgres"]);
    assert!(!ok);
    assert!(said.contains("no fella.toml in this folder"), "{said}");

    // Once a system has run, the whole command is given.
    fella(&root.0, &root.0, &["init"]);
    let toml = root.0.join("my-desk/fella.toml");
    let state = root.0.join("home/state/my-desk");
    std::fs::create_dir_all(&state).unwrap();
    std::fs::write(
        state.join("status.json"),
        format!(
            r#"{{"name":"my-desk","config":"{}","supervisor_pid":1,"started":1,"ended":true,"processes":[]}}"#,
            toml.display()
        ),
    )
    .unwrap();
    let (_, said) = fella(&root.0, &root.0, &["logs", "postgres"]);
    let folder = root.0.join("my-desk");
    let whole = format!("fella logs postgres -c {}", folder.display());
    assert!(said.contains(&whole), "{said}");

    // And `-c` takes that folder.
    let (ok, said) = fella(
        &root.0,
        &root.0,
        &["status", "-c", folder.to_str().unwrap()],
    );
    assert!(ok, "{said}");
}

#[test]
fn the_system_file_can_be_named_before_the_command() {
    let root = Scratch::new("before");
    fella(&root.0, &root.0, &["init"]);
    let (ok, said) = fella(&root.0, &root.0, &["-c", "my-desk", "status"]);
    assert!(ok, "{said}");
    // Nothing that is not a command sends it round in circles.
    let (ok, _) = fella(&root.0, &root.0, &["-c", "-c", "-c"]);
    assert!(!ok);
}

/// Runs `fella init` in a terminal of its own, made by Python's `pty`, as
/// the standard library has none, and types `answers`, each once its
/// question's `›` shows.
#[test]
fn init_asks_a_person_for_a_folder_and_a_key_and_no_more() {
    let root = Scratch::new("asks");
    // A Docker that answers, so nothing is asked about it.
    let docker = root.0.join("bin/docker");
    std::fs::write(&docker, "#!/bin/sh\nexit 0\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let typist = r#"
import os, pty, sys
answers = sys.argv[2].split("|")
pid, fd = pty.fork()
if pid == 0:
    os.execv(sys.argv[1], ["fella", "init"])
said = asked = b""
while True:
    try:
        new = os.read(fd, 65536)
    except OSError:
        break
    if not new:
        break
    said += new
    asked += new
    if "›".encode() in asked and answers:
        asked = b""
        import time; time.sleep(0.5)
        os.write(fd, answers.pop(0).encode() + b"\n")
os.write(1, said)
sys.exit(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
"#;
    let out = Command::new("python3")
        .args([
            "-c",
            typist,
            env!("CARGO_BIN_EXE_fella"),
            "desk|sk-ant-secret1",
        ])
        .current_dir(&root.0)
        .env_remove("FELLA_CONFIG")
        .env("FELLA_HOME", root.0.join("home"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.0.join("bin").display()),
        )
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{said}");
    assert_eq!(said.matches('◆').count(), 2, "{said}");
    assert!(!said.contains("sk-ant-secret1"), "the key shows: {said}");
    let env = std::fs::read_to_string(root.0.join("desk/env/agent-workspace")).unwrap();
    assert!(
        env.contains("AW_UPSTREAM_API_KEY=sk-ant-secret1\n"),
        "{env}"
    );
}

/// On a Mac, a system in Documents whose supervisor macOS refuses. A stand-in
/// `launchctl` writes to the log what the refused supervisor does.
#[test]
#[cfg(target_os = "macos")]
fn a_folder_macos_refuses_is_said_at_once_with_the_way_out() {
    use std::os::unix::fs::PermissionsExt;
    let root = Scratch::new("tcc");
    let bin = root.0.join("bin");
    let launchctl = r#"#!/bin/sh
echo "$1" >>"$FELLA_HOME/launchctl"
case $1 in
print) exit 1 ;;
bootstrap) echo "fella: $HOME/Documents/desk/fella.toml: Operation not permitted (os error 1)" >>"$FELLA_HOME/logs/desk/fella.log" ;;
esac
"#;
    for (name, text) in [("docker", "#!/bin/sh\n"), ("launchctl", launchctl)] {
        std::fs::write(bin.join(name), text).unwrap();
        std::fs::set_permissions(bin.join(name), std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    std::fs::create_dir_all(root.0.join("Documents")).unwrap();
    std::fs::create_dir_all(root.0.join("home")).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_fella"))
            .args(args)
            .current_dir(root.0.join("Documents"))
            .env_remove("FELLA_CONFIG")
            .env("HOME", &root.0)
            .env("FELLA_HOME", root.0.join("home"))
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .output()
            .unwrap();
        String::from_utf8([out.stdout, out.stderr].concat()).unwrap()
    };
    run(&["init", "desk"]);
    let began = std::time::Instant::now();
    let said = run(&["up", "-c", "desk"]);
    assert!(
        said.contains("does not let fella use your Documents folder"),
        "{said}"
    );
    assert!(said.contains("Files & Folders"), "{said}");
    assert!(began.elapsed().as_secs() < 20, "it is said at once");
    // It is not left to be started again and again.
    let asked = std::fs::read_to_string(root.0.join("home/launchctl")).unwrap();
    assert!(asked.trim_end().ends_with("bootout"), "{asked}");
}
