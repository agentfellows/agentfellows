//! MCP servers that are programs (RFC 0018), run under macOS's sandbox:
//! a test program tries to reach what it was given and what it was not.
#![cfg(target_os = "macos")]

use std::path::{Path, PathBuf};

use agent_armory::manifest::Level;
use agent_armory::program::{Confine, Program, Running};
use serde_json::json;

/// A fresh folder of the test's own, by the path the kernel sees.
fn folder(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("armory-program-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    std::fs::canonicalize(&p).unwrap()
}

fn script() -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/mcp_program.py")
        .to_string_lossy()
        .into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_reaches_only_what_it_was_given() {
    // The user's home, with a folder given to the program, a folder kept
    // from it, and a folder of the keys with their socket.
    let user = folder("user");
    for d in ["Brand", "Drafts", "Private", "Keys"] {
        std::fs::create_dir_all(user.join(d)).unwrap();
    }
    std::fs::write(user.join("Brand/logo.txt"), "the logo").unwrap();
    std::fs::write(user.join("Private/diary.txt"), "kept").unwrap();
    std::fs::write(user.join("Brand/key.txt"), "a key inside a given folder").unwrap();
    let socket = user.join("Keys/broker.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = tcp.local_addr().unwrap().port();

    let mut env = std::collections::BTreeMap::new();
    env.insert("SERVICE_TOKEN".to_string(), "t0ken".to_string());
    let program = Program {
        command: vec!["python3".into(), script()],
        env,
        read: vec![user.join("Brand")],
        change: vec![user.join("Drafts")],
        network: false,
    };
    let confine = Confine {
        user_home: user.clone(),
        home: folder("home"),
        never: vec![user.join("Keys"), user.join("Brand/key.txt")],
    };
    let mut p = Running::start(&program, &confine, "/usr/bin")
        .await
        .unwrap();

    let tools = p.tools().await.unwrap();
    let levels: Vec<(&str, Level)> = tools.iter().map(|t| (t.name.as_str(), t.level)).collect();
    assert_eq!(
        levels,
        [
            ("read_file", Level::Read),
            ("write_file", Level::Write),
            ("connect", Level::Destructive),
            ("environment", Level::Read),
            ("pid", Level::Read),
        ]
    );

    let read = |path: PathBuf| json!({ "path": path });
    assert_eq!(
        p.call("read_file", &read(user.join("Brand/logo.txt")))
            .await,
        Ok(json!({ "text": "the logo" }))
    );
    for kept in [user.join("Private/diary.txt"), user.join("Brand/key.txt")] {
        let e = p.call("read_file", &read(kept.clone())).await.unwrap_err();
        assert!(e.contains("Operation not permitted"), "{kept:?}: {e}");
    }
    assert_eq!(
        p.call("write_file", &read(user.join("Drafts/post.txt")))
            .await,
        Ok(json!({ "text": "written" }))
    );
    for denied in [
        user.join("Brand/new.txt"),
        std::env::temp_dir().join("armory-out.txt"),
    ] {
        let e = p
            .call("write_file", &read(denied.clone()))
            .await
            .unwrap_err();
        assert!(e.contains("Operation not permitted"), "{denied:?}: {e}");
    }
    let e = p
        .call("connect", &json!({ "socket": socket }))
        .await
        .unwrap_err();
    assert!(e.contains("not permitted"), "the socket: {e}");
    let e = p
        .call("connect", &json!({ "port": port }))
        .await
        .unwrap_err();
    assert!(e.contains("not permitted"), "a port: {e}");

    let names = p.call("environment", &json!({})).await.unwrap();
    let names: Vec<String> = serde_json::from_str(names["text"].as_str().unwrap()).unwrap();
    for n in ["HOME", "PATH", "SERVICE_TOKEN", "TMPDIR"] {
        assert!(names.contains(&n.to_string()), "{names:?}");
    }
    assert!(
        !names.iter().any(|n| n == "CARGO" || n == "USER"),
        "{names:?}"
    );
    p.stop().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_network_on_this_machine_stays_out_of_reach() {
    let user = folder("net-user");
    let socket = folder("net-keys").join("broker.sock");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
    let tcp = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = tcp.local_addr().unwrap().port();
    let program = Program {
        command: vec!["python3".into(), script()],
        network: true,
        ..Default::default()
    };
    let confine = Confine {
        user_home: user,
        home: folder("net-home"),
        never: vec![],
    };
    let mut p = Running::start(&program, &confine, "/usr/bin")
        .await
        .unwrap();
    let e = p
        .call("connect", &json!({ "port": port }))
        .await
        .unwrap_err();
    assert!(e.contains("not permitted"), "{e}");
    let e = p
        .call("connect", &json!({ "socket": socket }))
        .await
        .unwrap_err();
    assert!(e.contains("not permitted"), "the socket: {e}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_pages_forever_is_cut_off() {
    let mut env = std::collections::BTreeMap::new();
    env.insert("ENDLESS_PAGES".to_string(), "1".to_string());
    let program = Program {
        command: vec!["python3".into(), script()],
        env,
        ..Default::default()
    };
    let confine = Confine {
        user_home: folder("endless-user"),
        home: folder("endless-home"),
        never: vec![],
    };
    let mut p = Running::start(&program, &confine, "/usr/bin")
        .await
        .unwrap();
    let listed = tokio::time::timeout(std::time::Duration::from_secs(20), p.tools())
        .await
        .expect("the listing never ended");
    assert_eq!(listed.map(|t| t.len()), Ok(0));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_is_not_there_or_not_pinned_is_refused() {
    let confine = Confine {
        user_home: folder("none-user"),
        home: folder("none-home"),
        never: vec![],
    };
    let missing = Program {
        command: vec!["no-such-mcp-program".into()],
        ..Default::default()
    };
    let e = Running::start(&missing, &confine, "/usr/bin")
        .await
        .err()
        .unwrap();
    assert!(e.contains("not installed"), "{e}");
    let loose = Program {
        command: vec!["npx".into(), "-y".into(), "some-server".into()],
        ..Default::default()
    };
    let e = Running::start(&loose, &confine, "/usr/bin")
        .await
        .err()
        .unwrap();
    assert!(e.contains("exact version"), "{e}");
}

/// The published files server through `npx`, with this machine's real
/// home denied but one folder in it: run by hand with `--ignored`, as it
/// downloads the package.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn the_files_server_runs_through_npx() {
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    let given = home.join(format!(".armory-program-test-{}", std::process::id()));
    std::fs::create_dir_all(&given).unwrap();
    std::fs::write(given.join("brand.txt"), "the brand").unwrap();
    let given = std::fs::canonicalize(&given).unwrap();
    let program = Program {
        command: vec![
            "npx".into(),
            "-y".into(),
            "@modelcontextprotocol/server-filesystem@2.2.0".into(),
            given.to_string_lossy().into_owned(),
        ],
        read: vec![given.clone()],
        network: true,
        ..Default::default()
    };
    let confine = Confine {
        user_home: home,
        home: folder("npx-home"),
        never: vec![],
    };
    let path = std::env::var("PATH").unwrap();
    let mut p = Running::start(&program, &confine, &path).await.unwrap();
    let tools = p.tools().await.unwrap();
    assert!(
        tools.iter().any(|t| t.name == "read_text_file"),
        "{tools:?}"
    );
    let answer = p
        .call(
            "read_text_file",
            &json!({ "path": given.join("brand.txt") }),
        )
        .await
        .unwrap();
    assert!(answer.to_string().contains("the brand"), "{answer}");
    p.stop().await;
    std::fs::remove_dir_all(&given).unwrap();
}
