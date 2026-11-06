//! fella-fs as a program of the control plane, under macOS's sandbox
//! (RFC 0001, step 1): it reads its folder, and even with --change the
//! sandbox keeps writes to the folders it was given to change.
#![cfg(target_os = "macos")]

use agent_armory::program::{Confine, Program, Running};
use serde_json::json;

fn folder(name: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("fella-fs-sb-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    std::fs::canonicalize(&p).unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn fella_fs_runs_in_the_sandbox() {
    let user = folder("user");
    std::fs::create_dir_all(user.join("Brand")).unwrap();
    std::fs::write(user.join("Brand/guide.md"), "Brand guide").unwrap();
    let brand = user.join("Brand").to_string_lossy().into_owned();
    let confine = Confine {
        user_home: user.clone(),
        home: folder("home"),
        never: vec![],
    };
    let run = |change: bool, read: Vec<std::path::PathBuf>, write: Vec<std::path::PathBuf>| {
        let mut command = vec![env!("CARGO_BIN_EXE_fella-fs").to_string()];
        if change {
            command.push("--change".into());
        }
        command.push(brand.clone());
        Program {
            command,
            read,
            change: write,
            ..Default::default()
        }
    };

    // Reading only.
    let mut p = Running::start(
        &run(false, vec![user.join("Brand")], vec![]),
        &confine,
        "/usr/bin",
    )
    .await
    .unwrap();
    let names: Vec<String> = p
        .tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(names, ["list_folder", "read_file", "file_info", "search"]);
    assert_eq!(
        p.call("read_file", &json!({ "path": "guide.md" }))
            .await
            .unwrap(),
        json!({ "text": "Brand guide" })
    );
    p.stop().await;

    // --change, but the sandbox gave the folder to read only: the write is
    // refused by macOS, the second wall.
    let mut p = Running::start(
        &run(true, vec![user.join("Brand")], vec![]),
        &confine,
        "/usr/bin",
    )
    .await
    .unwrap();
    let e = p
        .call("create_file", &json!({ "path": "new.md", "text": "x" }))
        .await
        .unwrap_err();
    assert!(e.contains("not permitted"), "{e}");
    assert!(!user.join("Brand/new.md").exists());
    p.stop().await;

    // Given to change, it writes.
    let mut p = Running::start(
        &run(true, vec![], vec![user.join("Brand")]),
        &confine,
        "/usr/bin",
    )
    .await
    .unwrap();
    p.call("create_file", &json!({ "path": "new.md", "text": "x" }))
        .await
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(user.join("Brand/new.md")).unwrap(),
        "x"
    );
    p.stop().await;
}
