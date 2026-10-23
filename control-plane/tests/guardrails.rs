//! A run's tool calls kept as agent-guard's history, refused ones too, and
//! checked by a policy against it.

mod common;

use agent_guard::{Policy, Verdict};
use agentfellows_control_plane::guardrails;
use common::{connect, fresh_db};
use serde_json::json;

const COMPANY: &str = "0196f6a2-0000-7000-8000-000000000001";
const RUN: &str = "0196f6a2-0000-7000-8000-0000000000a1";
const OTHER_RUN: &str = "0196f6a2-0000-7000-8000-0000000000a2";

#[tokio::test]
async fn a_runs_calls_are_its_history_oldest_first() {
    let c = connect(&fresh_db().await).await;
    let query = json!({ "query": "open source" });
    let found = json!({ "results": [] });
    guardrails::remember(&c, COMPANY, RUN, "web_search", &query, Some(&found), None)
        .await
        .unwrap();
    guardrails::remember(
        &c,
        COMPANY,
        RUN,
        "web_search",
        &query,
        None,
        Some("one-search"),
    )
    .await
    .unwrap();
    guardrails::remember(&c, COMPANY, OTHER_RUN, "web_fetch", &query, None, None)
        .await
        .unwrap();

    let history = guardrails::history(&c, RUN).await.unwrap();
    assert_eq!(history.len(), 2, "only this run's calls");
    assert_eq!(history[0].result, Some(found));
    assert_eq!(history[1].refused_by.as_deref(), Some("one-search"));

    let policy = Policy::from_json(
        r#"{ "rules": [ { "kind": "max_calls", "id": "one-search",
                          "tool": "web_search", "per_run": 1 } ] }"#,
    )
    .unwrap();
    match policy.check(&history, "web_search", &query) {
        Verdict::Deny { rule, .. } => assert_eq!(rule, "one-search"),
        Verdict::Allow { .. } => panic!("a second search was allowed"),
    }
}
