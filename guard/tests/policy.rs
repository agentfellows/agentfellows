//! A news desk's agent searches for stories and drafts notes about them.
//! Each test checks one kind of rule through the public API.

use agent_guard::{Call, Policy, Verdict};
use serde_json::{Value, json};

const POLICY: &str = r#"{"rules": [
  {"kind": "max_calls", "id": "search-limit", "tool": "news_search", "per_run": 2},
  {"kind": "deny_pattern", "id": "no-mentions", "tool": "draft_note", "argument": "text",
   "pattern": "(^|[^\\w])@[A-Za-z0-9][A-Za-z0-9.-]*",
   "message": "notes may not mention accounts; rewrite without the @handle"},
  {"kind": "max_length", "id": "short", "tool": "draft_note", "argument": "text", "chars": 120},
  {"kind": "numbers_from_source", "id": "numbers", "tool": "draft_note", "argument": "text", "source": "cited"},
  {"kind": "require_source", "id": "cited", "tool": "draft_note", "argument": "source_url",
   "from": ["news_search"], "path": "stories[].url"}
]}"#;

fn policy() -> Policy {
    Policy::from_json(POLICY).expect("the policy is valid")
}

fn search_result() -> Call {
    Call::ran(
        "news_search",
        json!({ "query": "open source" }),
        Some(json!({ "stories": [
            { "url": "https://news.example/a", "text": "Tool A reaches 1,200 users", "likes": 4 },
            { "url": "https://news.example/b", "text": "Tool B ships version 2.5" }
        ]})),
    )
}

fn denied_by(v: &Verdict) -> &str {
    match v {
        Verdict::Deny { rule, .. } => rule,
        Verdict::Allow { .. } => "allowed",
    }
}

fn note(text: &str, url: &str) -> Value {
    json!({ "text": text, "source_url": url })
}

#[test]
fn a_cited_note_is_allowed_with_its_source() {
    let v = policy().check(
        &[search_result()],
        "draft_note",
        &note("Tool A now has 1200 users.", "https://news.example/a"),
    );
    match v {
        Verdict::Allow { sources } => {
            assert_eq!(sources.len(), 1);
            assert_eq!(sources[0].rule, "cited");
            assert_eq!(
                sources[0].record["likes"], 4,
                "the whole story is the source"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_source_must_come_from_this_runs_results() {
    let p = policy();
    let made_up = p.check(
        &[search_result()],
        "draft_note",
        &note("Tool C!", "https://news.example/c"),
    );
    assert_eq!(denied_by(&made_up), "cited");
    let missing = p.check(
        &[search_result()],
        "draft_note",
        &json!({ "text": "Tool A!" }),
    );
    assert_eq!(denied_by(&missing), "cited");
    let nothing_searched = p.check(
        &[],
        "draft_note",
        &note("Tool A!", "https://news.example/a"),
    );
    assert_eq!(denied_by(&nothing_searched), "cited");
}

#[test]
fn numbers_must_be_the_sources() {
    let v = policy().check(
        &[search_result()],
        "draft_note",
        &note("Tool A has 14 likes.", "https://news.example/a"),
    );
    match v {
        Verdict::Deny { rule, reason, .. } => {
            assert_eq!(rule, "numbers");
            assert!(reason.contains("14"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    // The number of another story does not count.
    let other_story = policy().check(
        &[search_result()],
        "draft_note",
        &note("Tool A, version 2.5.", "https://news.example/a"),
    );
    assert_eq!(denied_by(&other_story), "numbers");
}

#[test]
fn a_pattern_denies_with_its_message() {
    let v = policy().check(
        &[search_result()],
        "draft_note",
        &note("Thanks @tool.dev for Tool A", "https://news.example/a"),
    );
    assert_eq!(
        v,
        Verdict::Deny {
            rule: "no-mentions".into(),
            reason: "notes may not mention accounts; rewrite without the @handle".into(),
            stop: false,
        }
    );
    // An email address is not a mention.
    let email = policy().check(
        &[search_result()],
        "draft_note",
        &note(
            "Write to team@news.example about Tool A",
            "https://news.example/a",
        ),
    );
    assert_eq!(denied_by(&email), "allowed");
}

#[test]
fn length_is_counted_in_characters() {
    let long = "é".repeat(121);
    let v = policy().check(
        &[search_result()],
        "draft_note",
        &note(&long, "https://news.example/a"),
    );
    assert_eq!(denied_by(&v), "short");
}

#[test]
fn calls_are_limited_per_run() {
    let p = policy();
    let search = json!({ "query": "x" });
    assert_eq!(
        denied_by(&p.check(&[search_result()], "news_search", &search)),
        "allowed"
    );
    let twice = [search_result(), search_result()];
    assert_eq!(
        denied_by(&p.check(&twice, "news_search", &search)),
        "search-limit"
    );
}

#[test]
fn a_tool_without_rules_is_allowed() {
    assert_eq!(
        policy().check(&[], "weather", &json!({})),
        Verdict::Allow { sources: vec![] }
    );
}

#[test]
fn bad_policies_are_refused() {
    let cases = [
        r#"{"rules": [{"kind": "explode", "id": "x", "tool": "t"}]}"#,
        r#"{"rules": [{"kind": "deny_pattern", "id": "x", "tool": "t", "argument": "a", "pattern": "("}]}"#,
        r#"{"rules": [{"kind": "max_calls", "id": "x", "tool": "t", "per_run": 1},
                      {"kind": "max_calls", "id": "x", "tool": "u", "per_run": 1}]}"#,
        r#"{"rules": [{"kind": "max_calls", "id": "x", "tool": "t", "per_run": 0}]}"#,
        r#"{"rules": [{"kind": "require_source", "id": "x", "tool": "t", "argument": "a", "from": ["s"], "path": "a[0]"}]}"#,
        r#"{"rules": [{"kind": "numbers_from_source", "id": "x", "tool": "t", "argument": "a", "source": "nope"}]}"#,
        r#"{"rules": [{"kind": "max_calls", "id": "x", "tool": "t", "per_run": 1, "typo": true}]}"#,
    ];
    for case in cases {
        assert!(Policy::from_json(case).is_err(), "{case}");
    }
}

/// A record's id or hash has digits that are not claims. With `fields`,
/// only the fields named count as the source's numbers.
#[test]
fn numbers_can_come_from_named_fields_only() {
    let rules = |fields: &str| {
        Policy::from_json(&format!(
            r#"{{"rules": [
              {{"kind": "require_source", "id": "cited", "tool": "draft_note", "argument": "source_url",
                "from": ["news_search"], "path": "stories[].url"}},
              {{"kind": "numbers_from_source", "id": "numbers", "tool": "draft_note", "argument": "text",
                "source": "cited"{fields}}}
            ]}}"#
        ))
        .unwrap()
    };
    let history = vec![Call::ran(
        "news_search",
        json!({ "query": "tools" }),
        Some(json!({ "stories": [{
            "url": "https://news.example/a", "id": "c4d-77", "text": "Tool A starts in 40 ms",
        }]})),
    )];
    let draft = note("Tool A starts in 4 ms", "https://news.example/a");
    // Every field: the id's "4" lets the wrong number through.
    let all = rules("").check(&history, "draft_note", &draft);
    assert_eq!(denied_by(&all), "allowed");
    let named = rules(r#", "fields": ["text"]"#).check(&history, "draft_note", &draft);
    assert_eq!(denied_by(&named), "numbers");
    let right = note("Tool A starts in 40 ms", "https://news.example/a");
    let ok = rules(r#", "fields": ["text"]"#).check(&history, "draft_note", &right);
    assert_eq!(denied_by(&ok), "allowed");
}

/// ADR 0003: an agent calling the same tool with the same arguments again
/// and again is in a loop. It is refused, and after enough refusals the
/// verdict asks to stop the run; the refused attempts are in the history.
#[test]
fn a_repeated_call_is_refused_then_stops_the_run() {
    let policy = Policy::from_json(
        r#"{"rules": [
          {"kind": "max_repeats", "id": "same-call", "tool": "*", "times": 2, "stop_after": 3}
        ]}"#,
    )
    .unwrap();
    let args = json!({ "query": "open source" });
    let mut history = vec![
        Call::ran("news_search", args.clone(), None),
        Call::ran("news_search", args.clone(), None),
    ];
    // Different arguments, or another tool, are not a repeat.
    let other = json!({ "query": "closed source" });
    assert_eq!(
        denied_by(&policy.check(&history, "news_search", &other)),
        "allowed"
    );
    assert_eq!(
        denied_by(&policy.check(&history, "draft_note", &args)),
        "allowed"
    );

    // The third and fourth tries are refused, the fifth stops the run.
    for attempt in 3..=5 {
        match policy.check(&history, "news_search", &args) {
            Verdict::Deny { rule, reason, stop } => {
                assert_eq!(rule, "same-call");
                assert!(reason.contains("2 times"), "{reason}");
                assert_eq!(stop, attempt == 5, "attempt {attempt}");
            }
            other => panic!("attempt {attempt}: {other:?}"),
        }
        history.push(Call::refused("news_search", args.clone(), "same-call"));
    }
}

/// The tool `*` counts every tool together, and refused attempts never
/// count towards a limit.
#[test]
fn every_tool_can_share_one_limit() {
    let policy = Policy::from_json(
        r#"{"rules": [
          {"kind": "max_calls", "id": "calls", "tool": "*", "per_run": 3, "stop_after": 1}
        ]}"#,
    )
    .unwrap();
    let history = vec![
        Call::ran("news_search", json!({ "query": "a" }), None),
        Call::refused("draft_note", json!({ "text": "x" }), "short"),
        Call::ran("draft_note", json!({ "text": "y" }), None),
    ];
    assert_eq!(
        denied_by(&policy.check(&history, "news_search", &json!({ "query": "b" }))),
        "allowed",
        "a refused attempt is not a call"
    );
    let mut more = history.clone();
    more.push(Call::ran("news_search", json!({ "query": "b" }), None));
    match policy.check(&more, "draft_note", &json!({ "text": "z" })) {
        Verdict::Deny { rule, reason, stop } => {
            assert_eq!(rule, "calls");
            assert!(reason.contains("3 tool calls"), "{reason}");
            assert!(stop, "stop_after 1 stops at the first refusal");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn only_counting_rules_may_name_every_tool() {
    for bad in [
        r#"{"kind": "max_length", "id": "x", "tool": "*", "argument": "text", "chars": 5}"#,
        r#"{"kind": "max_repeats", "id": "x", "tool": "*", "times": 0}"#,
        r#"{"kind": "max_calls", "id": "x", "tool": "a", "per_run": 2, "stop_after": 0}"#,
    ] {
        let text = format!(r#"{{"rules": [{bad}]}}"#);
        assert!(Policy::from_json(&text).is_err(), "{bad}");
    }
}

/// A rule on `*` can leave tools out: starting the same task again after it
/// was sent back is a fair retry, not a loop.
#[test]
fn a_rule_on_every_tool_can_leave_some_out() {
    let policy = Policy::from_json(
        r#"{"rules": [
          {"kind": "max_repeats", "id": "same-call", "tool": "*", "times": 1, "except": ["task_start"]}
        ]}"#,
    )
    .unwrap();
    let start = json!({ "task": "t1" });
    let history = vec![Call::ran("task_start", start.clone(), None)];
    assert_eq!(
        denied_by(&policy.check(&history, "task_start", &start)),
        "allowed"
    );
    let search = json!({ "query": "a" });
    let history = vec![Call::ran("news_search", search.clone(), None)];
    assert_eq!(
        denied_by(&policy.check(&history, "news_search", &search)),
        "same-call"
    );
    let bad = r#"{"rules": [{"kind": "max_calls", "id": "x", "tool": "a", "per_run": 2, "except": ["b"]}]}"#;
    assert!(Policy::from_json(bad).is_err(), "except needs the tool *");
}

/// A call whose answer changed is not a loop: the agent learned something.
#[test]
fn a_repeat_with_a_new_answer_is_not_a_loop() {
    let policy = Policy::from_json(
        r#"{"rules": [{"kind": "max_repeats", "id": "same-call", "tool": "*", "times": 2}]}"#,
    )
    .unwrap();
    let list = json!({});
    let changed = vec![
        Call::ran("queue_list", list.clone(), Some(json!({ "items": [1] }))),
        Call::ran("queue_list", list.clone(), Some(json!({ "items": [] }))),
    ];
    assert_eq!(
        denied_by(&policy.check(&changed, "queue_list", &list)),
        "allowed"
    );
    let mut same = changed.clone();
    same.push(Call::ran(
        "queue_list",
        list.clone(),
        Some(json!({ "items": [] })),
    ));
    assert_eq!(
        denied_by(&policy.check(&same, "queue_list", &list)),
        "same-call",
        "the last two got the same answer"
    );
}
