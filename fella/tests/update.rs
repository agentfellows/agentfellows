//! `fella update` end to end: a running system moved from one version to
//! the next, each step's command run from the right version and told what
//! the update is, and a version whose check fails rolled back to the one
//! before, which runs again.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

fn fella(home: &Path) -> Command {
    let mut c = Command::new(env!("CARGO_BIN_EXE_fella"));
    c.env("FELLA_HOME", home).env("FELLA_TEST_FAST", "1");
    c
}

fn run(cmd: &mut Command) -> Output {
    cmd.output().unwrap()
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A web server for the version's folder. Not `python3 -m http.server`:
/// that looks up the host's name before it serves, which hung on macOS
/// runners in CI.
const SERVER: &str = "import socketserver, sys, http.server as h; \
socketserver.TCPServer.allow_reuse_address = True; \
s = socketserver.TCPServer((\"127.0.0.1\", int(sys.argv[1])), h.SimpleHTTPRequestHandler); \
print(\"serving\"); s.serve_forever()";

/// A version: a web server on `port` serving the version's own folder,
/// whose file `VERSION` says which one it is, and steps that write what
/// they were told to `steps.log` in the app folder. `check` is the check
/// step's shell command.
fn version(app: &Path, name: &str, port: u16, check: &str) -> PathBuf {
    let dir = app.join("versions").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("VERSION"), name).unwrap();
    let log = app.join("steps.log").display().to_string();
    let say = |step: &str| {
        format!(
            r#"["sh", "-c", "echo {name} {step} $FELLA_UPDATE_FROM-$FELLA_UPDATE_TO $FELLA_UPDATE_OUTCOME >> {log}"]"#
        )
    };
    std::fs::write(
        dir.join("fella.toml"),
        format!(
            r#"
name = "update-demo"

[update]
wait = 20
prepare = {prepare}
drain = {drain}
backup = {backup}
check = ["sh", "-c", "{check}"]
resume = {resume}

[[process]]
name = "web"
run = ["python3", "-I", "-u", "-c", '{SERVER}', "{port}"]
ready = "http://127.0.0.1:{port}/VERSION"
ready_timeout = 15
"#,
            prepare = say("prepare"),
            drain = say("drain"),
            backup = say("backup"),
            resume = say("resume"),
        ),
    )
    .unwrap();
    dir
}

fn serving(port: u16, home: &Path) -> String {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let out =
            run(Command::new("curl").args(["-s", &format!("http://127.0.0.1:{port}/VERSION")]));
        if out.status.success() {
            return String::from_utf8_lossy(&out.stdout).to_string();
        }
        assert!(
            Instant::now() < deadline,
            "nothing serves on {port}; the process's log:\n{}",
            std::fs::read_to_string(home.join("logs/update-demo/web.log")).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn an_update_moves_the_link_and_a_failed_one_goes_back() {
    let root = std::env::temp_dir().join(format!("fella-test-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let app = root.join("app");
    let home = root.join("home");
    let port = free_port();
    version(&app, "v1", port, "true");
    let v2 = version(&app, "v2", port, "true");
    let v3 = version(&app, "v3", port, "exit 1");

    // v1 runs, started from the link as an update would start it.
    std::os::unix::fs::symlink("versions/v1", app.join("current")).unwrap();
    let mut supervisor = fella(&home)
        .args(["supervise", "-c"])
        .arg(app.join("current/fella.toml"))
        .spawn()
        .unwrap();
    assert_eq!(serving(port, &home), "v1");

    let out = run(fella(&home).arg("update").arg(&v2));
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let _ = supervisor.wait();
    assert_eq!(serving(port, &home), "v2");
    assert_eq!(
        std::fs::read_link(app.join("current")).unwrap(),
        PathBuf::from("versions/v2")
    );
    let steps = std::fs::read_to_string(app.join("steps.log")).unwrap();
    assert_eq!(
        steps, "v2 prepare v1-v2\nv1 drain v1-v2\nv1 backup v1-v2\nv2 resume v1-v2 updated\n",
        "prepare from the new version, drain and backup from the running one"
    );

    // v3's check fails: v2 comes back.
    std::fs::remove_file(app.join("steps.log")).unwrap();
    let out = run(fella(&home).arg("update").arg(&v3));
    let err = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!out.status.success());
    assert!(
        err.contains("check failed") && err.contains("went back to v2"),
        "{err}"
    );
    assert_eq!(serving(port, &home), "v2");
    assert_eq!(
        std::fs::read_link(app.join("current")).unwrap(),
        PathBuf::from("versions/v2")
    );
    let steps = std::fs::read_to_string(app.join("steps.log")).unwrap();
    assert!(
        steps.ends_with("v2 resume v2-v3 rolled_back\n"),
        "the version running at the end resumes, told it was rolled back: {steps}"
    );

    let history = std::fs::read_to_string(home.join("state/update-demo/updates.jsonl")).unwrap();
    let outcomes: Vec<&str> = history
        .lines()
        .map(|l| {
            if l.contains("\"rolled_back\"") {
                "rolled_back"
            } else {
                "updated"
            }
        })
        .collect();
    assert_eq!(outcomes, ["updated", "rolled_back"]);

    // Updating to the version that runs changes nothing.
    let out = run(fella(&home).arg("update").arg(&v2));
    assert!(String::from_utf8_lossy(&out.stdout).contains("already runs v2"));

    let down = run(fella(&home)
        .args(["down", "-c"])
        .arg(app.join("current/fella.toml")));
    assert!(
        down.status.success(),
        "{}",
        String::from_utf8_lossy(&down.stderr)
    );
    let _ = std::fs::remove_dir_all(&root);
}
