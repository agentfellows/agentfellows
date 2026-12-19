//! The supervisor end to end, as `fella supervise` runs it: real
//! processes, a readiness check over HTTP, a process run once, an optional
//! process that always fails and is given up on without holding back the process
//! after it, a second supervisor refused, and everything stopped cleanly.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output};
use std::time::{Duration, Instant};

use serde_json::Value;

fn fella() -> Command {
    Command::new(env!("CARGO_BIN_EXE_fella"))
}

/// A folder of its own for each test, removed when it ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Scratch {
        let dir = std::env::temp_dir().join(format!("fella-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn status(home: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(home.join("state/demo/status.json")).ok()?;
    serde_json::from_str(&text).ok()
}

fn state_of(s: &Value, process: &str) -> String {
    s["processes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == process)
        .map(|p| p["state"].as_str().unwrap().to_string())
        .unwrap_or_default()
}

fn run(cmd: &mut Command) -> Output {
    cmd.output().unwrap()
}

fn wait_for(what: &str, home: &Path, mut done: impl FnMut(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if let Some(s) = status(home)
            && done(&s)
        {
            return s;
        }
        assert!(Instant::now() < deadline, "{what}: {:#?}", status(home));
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn stop(mut child: Child) -> std::process::ExitStatus {
    Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    child.wait().unwrap()
}

#[test]
fn processes_start_in_order_fail_alone_and_stop_cleanly() {
    let scratch = Scratch::new("order");
    let home = scratch.0.join("home");
    let port = free_port();
    let config = scratch.0.join("fella.toml");
    std::fs::write(
        &config,
        format!(
            r#"
name = "demo"
env = {{ GREETING = "hello" }}

[[process]]
name = "worker"
run = ["sh", "-c", "echo $GREETING from the worker; exec sleep 60"]
after = ["setup"]

[[process]]
name = "setup"
run = ["sh", "-c", "echo set up > setup.out"]
after = ["web"]
once = true

[[process]]
name = "web"
run = ["python3", "-m", "http.server", "{port}", "--bind", "127.0.0.1"]
ready = "http://127.0.0.1:{port}/"
ready_timeout = 20

[[process]]
name = "flaky"
run = ["sh", "-c", "echo broken >&2; exit 3"]
optional = true

[[process]]
name = "after-flaky"
run = ["sleep", "60"]
after = ["flaky"]
"#
        ),
    )
    .unwrap();

    let check = run(fella().args(["check", "-c"]).arg(&config));
    let order = String::from_utf8_lossy(&check.stdout).to_string();
    assert!(check.status.success(), "{order}");
    let web = order.find("  web").unwrap();
    let setup = order.find("  setup").unwrap();
    let worker = order.find("  worker").unwrap();
    assert!(web < setup && setup < worker, "{order}");

    let supervisor = fella()
        .args(["supervise", "-c"])
        .arg(&config)
        .env("FELLA_HOME", &home)
        .env("FELLA_TEST_FAST", "1")
        .spawn()
        .unwrap();

    let s = wait_for("every process settled", &home, |s| {
        state_of(s, "web") == "ready"
            && state_of(s, "setup") == "done"
            && state_of(s, "worker") == "running"
            && state_of(s, "flaky") == "failed"
            && state_of(s, "after-flaky") == "running"
    });
    let flaky = s["processes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "flaky")
        .unwrap();
    assert_eq!(
        flaky["restarts"], 4,
        "five failures: the first start and four more"
    );
    assert!(
        flaky["note"].as_str().unwrap().contains("gave up"),
        "{flaky}"
    );
    assert_eq!(
        std::fs::read_to_string(scratch.0.join("setup.out")).unwrap(),
        "set up\n"
    );

    let logs = home.join("logs/demo");
    assert!(
        std::fs::read_to_string(logs.join("worker.log"))
            .unwrap()
            .contains("hello from the worker")
    );
    assert_eq!(
        std::fs::read_to_string(logs.join("flaky.log"))
            .unwrap()
            .matches("broken")
            .count(),
        5
    );

    let shown = run(fella()
        .args(["status", "-c"])
        .arg(&config)
        .env("FELLA_HOME", &home));
    let shown = String::from_utf8_lossy(&shown.stdout).to_string();
    assert!(shown.starts_with("demo: running for"), "{shown}");
    assert!(shown.contains("exit 3; gave up"), "{shown}");

    // One supervisor a system.
    let second = run(fella()
        .args(["supervise", "-c"])
        .arg(&config)
        .env("FELLA_HOME", &home));
    assert!(!second.status.success());
    assert!(String::from_utf8_lossy(&second.stderr).contains("already run by another supervisor"));

    let ended = stop(supervisor);
    assert!(ended.success(), "{ended}");
    let s = status(&home).unwrap();
    assert_eq!(s["ended"], true);
    for process in ["web", "worker", "after-flaky"] {
        assert_eq!(state_of(&s, process), "stopped", "{process}");
    }
    assert_eq!(state_of(&s, "setup"), "done");
    assert!(
        std::net::TcpStream::connect(("127.0.0.1", port)).is_err(),
        "the web process's server is gone"
    );
    let shown = run(fella()
        .args(["status", "-c"])
        .arg(&config)
        .env("FELLA_HOME", &home));
    assert!(String::from_utf8_lossy(&shown.stdout).contains("not running"));
}

#[test]
fn a_process_not_ready_in_time_is_restarted_then_given_up() {
    let scratch = Scratch::new("ready");
    let home = scratch.0.join("home");
    let port = free_port();
    let config = scratch.0.join("fella.toml");
    std::fs::write(
        &config,
        format!(
            r#"
name = "demo"

[[process]]
name = "silent"
# Exits 0 when stopped, as a server that shuts down cleanly does: still a
# failure when fella stopped it for not being ready.
run = ["sh", "-c", "trap 'exit 0' TERM; sleep 60 & wait"]
ready = "tcp://127.0.0.1:{port}"
ready_timeout = 1

[[process]]
name = "needs-silent"
run = ["sleep", "60"]
after = ["silent"]
"#
        ),
    )
    .unwrap();
    let supervisor = fella()
        .args(["supervise", "-c"])
        .arg(&config)
        .env("FELLA_HOME", &home)
        .env("FELLA_TEST_FAST", "1")
        .spawn()
        .unwrap();
    let s = wait_for("silent given up", &home, |s| {
        state_of(s, "silent") == "failed"
    });
    assert_eq!(state_of(&s, "needs-silent"), "waiting", "it never started");
    let silent = &s["processes"][0];
    assert!(
        silent["note"].as_str().unwrap().contains("gave up"),
        "{silent}"
    );
    assert!(stop(supervisor).success());
}

/// Only macOS starts a system again by itself, so elsewhere `restart` must
/// refuse before it stops anything.
#[cfg(not(target_os = "macos"))]
#[test]
fn restart_leaves_a_system_it_could_not_start_again() {
    let scratch = Scratch::new("restart");
    let home = scratch.0.join("home");
    let config = scratch.0.join("fella.toml");
    std::fs::write(
        &config,
        "name = \"demo\"\n[[process]]\nname = \"worker\"\nrun = [\"sleep\", \"60\"]\n",
    )
    .unwrap();
    let supervisor = fella()
        .args(["supervise", "-c"])
        .arg(&config)
        .env("FELLA_HOME", &home)
        .spawn()
        .unwrap();
    wait_for("worker up", &home, |s| state_of(s, "worker") == "running");
    let restart = run(fella()
        .args(["restart", "-c"])
        .arg(&config)
        .env("FELLA_HOME", &home));
    assert!(!restart.status.success());
    assert_eq!(state_of(&status(&home).unwrap(), "worker"), "running");
    assert!(stop(supervisor).success());
}

/// RFC 0003: `[start] before` runs before any process starts, with the
/// file's variables and `FELLA_CONFIG`; the file it rewrites is read again,
/// so the processes start as the command left it. A command that fails does
/// not keep the processes from starting.
#[test]
fn a_command_before_start_may_rewrite_the_file() {
    let dir = Scratch::new("before-start");
    let home = dir.0.join("home");
    let config = dir.0.join("fella.toml");
    let before = dir.0.join("before.sh");
    // The command sees the file's variables, and swaps the word the process
    // writes in the file it was given.
    std::fs::write(
        &before,
        "#!/bin/sh\necho \"$GREETING\" > ran\nsed -i.bak 's/morning/evening/' \"$FELLA_CONFIG\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&before, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(
        &config,
        r#"name = "demo"
env = { GREETING = "hello" }

[start]
before = ["./before.sh"]

[[process]]
name = "say"
run = ["/bin/sh", "-c", "echo morning > said"]
once = true
"#,
    )
    .unwrap();
    let check = run(fella().args(["check", "-c"]).arg(&config));
    assert!(
        String::from_utf8_lossy(&check.stdout).contains("before start: "),
        "{check:?}"
    );

    let supervisor = fella()
        .args(["supervise", "-c"])
        .arg(&config)
        .env("FELLA_HOME", &home)
        .env("FELLA_TEST_FAST", "1")
        .spawn()
        .unwrap();
    wait_for("the process ran", &home, |s| state_of(s, "say") == "done");
    stop(supervisor);
    assert_eq!(
        std::fs::read_to_string(dir.0.join("ran")).unwrap(),
        "hello\n"
    );
    assert_eq!(
        std::fs::read_to_string(dir.0.join("said")).unwrap(),
        "evening\n",
        "the process started as the command left the file"
    );

    // A command that fails is said, and the processes start all the same.
    std::fs::write(&before, "#!/bin/sh\nexit 3\n").unwrap();
    let _ = std::fs::remove_file(dir.0.join("said"));
    let _ = std::fs::remove_dir_all(&home);
    let supervisor = fella()
        .args(["supervise", "-c"])
        .arg(&config)
        .env("FELLA_HOME", &home)
        .env("FELLA_TEST_FAST", "1")
        .spawn()
        .unwrap();
    wait_for("the process ran anyway", &home, |s| {
        state_of(s, "say") == "done"
    });
    stop(supervisor);
    assert_eq!(
        std::fs::read_to_string(dir.0.join("said")).unwrap(),
        "evening\n"
    );
}
