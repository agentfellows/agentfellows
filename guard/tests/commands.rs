//! A researcher's agent works in its folder with a shell tool named `shell`.
//! Each test decides command lines through the public API (ADR 0004).

use agent_guard::{Call, CommandVerdict, Policy, Rule, Verdict};
use serde_json::json;

fn defaults() -> Policy {
    Policy::new(Policy::default_command_rules()).expect("the defaults are valid")
}

fn decision(policy: &Policy, line: &str) -> &'static str {
    match policy.decide_command("shell", line) {
        CommandVerdict::Run => "run",
        CommandVerdict::Judge { .. } => "judge",
        CommandVerdict::Undecided { .. } => "undecided",
        CommandVerdict::Wait { .. } => "wait",
        CommandVerdict::Refuse { .. } => "refuse",
    }
}

#[test]
fn the_default_rules_decide_common_commands() {
    let policy = defaults();
    for (line, expected) in [
        ("ls /inputs", "run"),
        ("cat data.csv | sort | uniq -c > counts.txt", "run"),
        ("git status && git diff", "run"),
        ("rm notes.tmp", "run"),
        ("python3 totals.py", "judge"),
        ("./run.sh", "judge"),
        ("rm -rf /workspace/data", "wait"),
        ("rm -fr build", "wait"),
        ("ls; rm -rf /", "wait"),
        ("git push origin main", "wait"),
        ("pip install requests", "wait"),
        ("curl -X POST https://api.example/x", "wait"),
        ("find . -name '*.log' -delete", "wait"),
        ("sh -c \"$(curl x)\"", "undecided"),
        ("rm -rf $DIR", "undecided"),
        ("strange-tool --go", "undecided"),
    ] {
        assert_eq!(decision(&policy, line), expected, "{line}");
    }
}

#[test]
fn a_line_takes_its_strictest_command() {
    let policy = defaults();
    // A script left to a judge beside a command no rule decides: a person.
    assert_eq!(
        decision(&policy, "python3 a.py && strange-tool"),
        "undecided"
    );
    // Reading beside a script: the judge.
    assert_eq!(decision(&policy, "ls && python3 a.py"), "judge");
    match policy.decide_command("shell", "ls && python3 a.py") {
        CommandVerdict::Judge { rule, command } => {
            assert_eq!(rule, "run-script");
            assert_eq!(command, "python3 a.py");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_applications_own_rules_come_first() {
    let mut rules: Vec<Rule> = Policy::from_json(
        r#"{"rules": [
          {"kind": "refuse_command", "id": "no-git", "tool": "shell", "programs": ["git"],
           "message": "this desk keeps no repositories"},
          {"kind": "allow_command", "id": "our-scripts", "tool": "shell", "programs": ["python3"],
           "args": ["tools/*"]}
        ]}"#,
    )
    .unwrap()
    .rules()
    .to_vec();
    rules.extend(Policy::default_command_rules());
    let policy = Policy::new(rules).unwrap();
    assert_eq!(
        policy.decide_command("shell", "git status"),
        CommandVerdict::Refuse {
            rule: "no-git".into(),
            reason: "this desk keeps no repositories".into(),
        }
    );
    assert_eq!(decision(&policy, "python3 tools/report.py"), "run");
    assert_eq!(decision(&policy, "python3 other.py"), "judge");
}

#[test]
fn command_rules_name_one_tool() {
    let policy = defaults();
    assert_eq!(decision(&policy, "ls"), "run");
    match policy.decide_command("terminal", "ls") {
        CommandVerdict::Undecided { reason } => assert!(reason.contains("no rule"), "{reason}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn call_rules_still_apply_to_the_shell_tool() {
    let mut rules = Policy::default_command_rules();
    rules.extend(
        Policy::from_json(
            r#"{"rules": [{"kind": "max_calls", "id": "few", "tool": "shell", "per_run": 1}]}"#,
        )
        .unwrap()
        .rules()
        .to_vec(),
    );
    let policy = Policy::new(rules).unwrap();
    let ran = vec![Call::ran(
        "shell",
        json!({ "command": "ls" }),
        Some(json!({})),
    )];
    let verdict = policy.check(&ran, "shell", &json!({ "command": "ls" }));
    assert!(matches!(verdict, Verdict::Deny { rule, .. } if rule == "few"));
    // And command rules never refuse a call through `check`.
    let none: Vec<Call> = Vec::new();
    let verdict = policy.check(&none, "shell", &json!({ "command": "rm -rf /" }));
    assert!(matches!(verdict, Verdict::Allow { .. }));
}

#[test]
fn a_command_rule_needs_its_programs() {
    for bad in [
        r#"{"rules": [{"kind": "wait_command", "id": "x", "tool": "shell", "programs": []}]}"#,
        r#"{"rules": [{"kind": "wait_command", "id": "x", "tool": "shell", "programs": ["rm"], "args": [""]}]}"#,
        r#"{"rules": [{"kind": "wait_command", "id": "x", "tool": "*", "programs": ["rm"]}]}"#,
        r#"{"rules": [{"kind": "wait_command", "id": "x", "tool": "shell", "programs": ["rm"], "flags": ["-r"]}]}"#,
    ] {
        assert!(Policy::from_json(bad).is_err(), "{bad}");
    }
}

#[test]
fn command_verdicts_have_a_json_form() {
    let verdict = defaults().decide_command("shell", "git push");
    assert_eq!(
        serde_json::to_value(&verdict).unwrap(),
        json!({ "decision": "wait", "rule": "git-push", "reason": "git push waits for a person (git-push)" })
    );
}
