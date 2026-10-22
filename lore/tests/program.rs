//! The `agent-lore` command line (RFC 0001 step 3), on SQLite and on
//! Postgres.

mod common;

use std::process::{Command, Output};

/// Runs the program; its output, whether or not it succeeded.
fn run(db: &str, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agent-lore"))
        .args(args)
        .arg("--db")
        .arg(db)
        .output()
        .unwrap()
}

/// Runs the program and expects success; its standard output.
fn ok(db: &str, args: &[&str]) -> String {
    let out = run(db, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

/// Expects failure; its standard error.
fn fails(db: &str, args: &[&str]) -> String {
    let out = run(db, args);
    assert!(!out.status.success(), "{args:?} succeeded");
    String::from_utf8(out.stderr).unwrap()
}

fn sqlite(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("agent-lore-cli-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("memory.db").to_string_lossy().into_owned()
}

/// The first field of the first line: an id.
fn first_id(output: &str) -> String {
    output.split('\t').next().unwrap().trim().to_string()
}

/// Every command, in the order someone looking after memory would use them.
fn every_command(db: &str) {
    let me = ["--scope", "agent:researcher"];
    let lesson = ok(
        db,
        &[
            &["remember", "--kind", "lesson", "--trust", "trusted"][..],
            &me,
            &["Quote supplier prices with tax."],
        ]
        .concat(),
    );
    assert!(lesson.ends_with("\tcreated\n"), "{lesson}");
    let id = first_id(&lesson);
    let again = ok(
        db,
        &[
            &["remember", "--kind", "lesson"][..],
            &me,
            &["quote supplier prices  with tax."],
        ]
        .concat(),
    );
    assert_eq!(again, format!("{id}\texisting\n"));
    ok(
        db,
        &[
            &[
                "remember", "--kind", "episode", "--thread", "chat", "--source", "run-1",
            ][..],
            &me,
            &["Run 1: compared four suppliers."],
        ]
        .concat(),
    );

    let found = ok(db, &[&["recall"][..], &me, &["supplier prices"]].concat());
    assert!(
        found.starts_with(&format!(
            "{id}\tlesson\ttrusted\tagent:researcher\tv1\tQuote supplier prices with tax."
        )),
        "{found}"
    );
    let listed = ok(db, &[&["list", "--kind", "episode"][..], &me].concat());
    assert_eq!(listed.lines().count(), 1);
    assert!(listed.contains("\tepisode\tuntrusted\t"), "{listed}");

    ok(
        db,
        &[
            &["revise", "--trust", "trusted", "--by", "owner"][..],
            &me,
            &[id.as_str(), "Quote supplier prices without tax."],
        ]
        .concat(),
    );
    let got = ok(db, &[&["get"][..], &me, &[id.as_str()]].concat());
    assert!(
        got.contains("\tv2\tQuote supplier prices without tax."),
        "{got}"
    );
    let versions = ok(db, &[&["versions"][..], &me, &[id.as_str()]].concat());
    assert_eq!(versions.lines().count(), 2);
    assert!(
        versions
            .lines()
            .nth(1)
            .unwrap()
            .contains("\towner\tQuote supplier prices without tax."),
        "{versions}"
    );

    // The pack's text alone on standard output, ready for a hook.
    let pack = run(
        db,
        &[
            &[
                "pack",
                "--task",
                "Compare supplier prices",
                "--thread",
                "chat",
                "--run",
                "run-2",
            ][..],
            &me,
        ]
        .concat(),
    );
    assert!(pack.status.success());
    let text = String::from_utf8(pack.stdout).unwrap();
    assert!(text.starts_with("## Memory\n"), "{text}");
    assert!(
        text.contains("Run 1: compared four suppliers.") && text.contains("without tax"),
        "{text}"
    );
    let summary = String::from_utf8(pack.stderr).unwrap();
    assert!(
        summary.contains("2 records") && summary.contains("logged as pack"),
        "{summary}"
    );

    ok(
        db,
        &[&["forget", "--by", "owner"][..], &me, &[id.as_str()]].concat(),
    );
    let log = ok(db, &[&["pack-of"][..], &me, &["run-2"]].concat());
    assert!(log.starts_with("pack "), "{log}");
    assert!(
        log.contains(&format!("relevant\t{id}\tv2\tlesson\ttrusted\t(forgotten)")),
        "{log}"
    );

    let export = ok(db, &[&["export"][..], &me].concat());
    let records: Vec<serde_json::Value> = export
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(records.len(), 1, "the forgotten lesson is not exported");
    assert_eq!(records[0]["kind"], "episode");
    assert_eq!(records[0]["source"], "run-1");
    assert!(records[0]["created_at"].as_str().unwrap().ends_with('Z'));
    let episode = records[0]["id"].to_string();

    // Looking counts nothing as used; relabelling keeps the text.
    let found = ok(db, &[&["find"][..], &me, &["suppliers"]].concat());
    assert!(
        found.starts_with(&format!("{episode}\tepisode\tuntrusted")),
        "{found}"
    );
    let relabelled = ok(
        db,
        &[
            &["relabel", "--trust", "trusted", "--by", "owner"][..],
            &me,
            &[episode.as_str()],
        ]
        .concat(),
    );
    assert!(
        relabelled.contains("\tepisode\ttrusted\tagent:researcher\tv2\tRun 1:"),
        "{relabelled}"
    );

    // Sharing: a trusted lesson into the team, found from another scope.
    let tip = first_id(&ok(
        db,
        &[
            &["remember", "--kind", "lesson", "--trust", "trusted"][..],
            &me,
            &["Check two suppliers before quoting."],
        ]
        .concat(),
    ));
    let shared = ok(
        db,
        &[
            &["promote", "--to", "team:buyers", "--by", "lead"][..],
            &me,
            &[tip.as_str()],
        ]
        .concat(),
    );
    assert!(shared.ends_with("\tcreated\n"), "{shared}");
    let alike = ok(
        db,
        &[
            &["similar", "--in", "team:buyers"][..],
            &me,
            &[tip.as_str()],
        ]
        .concat(),
    );
    assert!(alike.contains("\tteam:buyers\t"), "{alike}");
    ok(
        db,
        &[&["forget", "--by", "owner"][..], &me, &[tip.as_str()]].concat(),
    );

    // Tidying: a preview first, then the real thing, then nothing left.
    let now = ["--episode-days", "0", "--keep-episodes", "0"];
    let preview = ok(db, &[&["tidy-preview"][..], &me, &now].concat());
    assert!(
        preview.starts_with(&format!("faded\t{episode}\t")),
        "{preview}"
    );
    assert_eq!(ok(db, &[&["list"][..], &me].concat()).lines().count(), 1);
    let tidied = ok(db, &[&["tidy", "--by", "tidy"][..], &me, &now].concat());
    assert_eq!(tidied.lines().count(), 1);
    assert_eq!(ok(db, &[&["list"][..], &me].concat()), "");
}

#[test]
fn every_command_on_sqlite() {
    every_command(&sqlite("every"));
}

/// `migrate` installs the schema as the owner and grants the application's
/// role; the commands then work as that role.
#[tokio::test]
async fn every_command_on_postgres() {
    let db = common::TestDb::empty().await;
    let owner = db.owner_url.clone();
    let app = db.app_url.clone();
    // The program blocks; run it off the test's async threads.
    let out = tokio::task::spawn_blocking(move || {
        ok(&owner, &["migrate", "--grant", common::APP]);
        every_command(&app);
        ok(&app, &["export", "--scope", "agent:researcher"])
    })
    .await
    .unwrap();
    assert_eq!(out, "", "tidying left nothing");
}

#[test]
fn mistakes_are_explained() {
    let db = sqlite("mistakes");
    assert!(fails(&db, &["list"]).contains("list needs --scope"));
    assert!(fails(&db, &["list", "--scope", "a", "--scop", "b"]).contains("does not take --scop"));
    assert!(
        fails(
            &db,
            &[
                "remember", "--scope", "a", "--scope", "b", "--kind", "fact", "x"
            ]
        )
        .contains("one --scope")
    );
    assert!(
        fails(&db, &["remember", "--scope", "a", "--kind", "rumour", "x"]).contains("--kind is")
    );
    assert!(fails(&db, &["get", "--scope", "a", "99"]).contains("no record 99"));
    assert!(fails(&db, &["frobnicate"]).contains("no command"));
    let help = ok(&db, &["help"]);
    assert!(help.contains("mcp") && help.contains("pack-of") && help.contains("tidy"));
    assert!(fails(&db, &["similar", "--scope", "a", "1"]).contains("needs --in"));
    assert!(fails(&db, &["relabel", "--scope", "a", "1"]).contains("relabel needs --trust"));
    assert!(
        fails(&db, &["tidy-preview", "--scope", "a", "--by", "me"]).contains("does not take --by")
    );
}
