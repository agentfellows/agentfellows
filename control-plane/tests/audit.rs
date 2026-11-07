//! The audit chain: appended, paged, searched and verified on Postgres;
//! tampering found; and events a Go program wrote, reproduced byte for byte.

mod common;

use agentfellows_control_plane::audit::{self, Actor, Entry, Event, Filter};
use chrono::{DateTime, Utc};
use common::{connect, fresh_db};

const COMPANY: &str = "0196f6a2-0000-7000-8000-000000000001";

fn entry(actor: &Actor, action: &str, target_id: &str, data: &str) -> Entry {
    Entry {
        actor: actor.clone(),
        action: action.into(),
        target_kind: "test".into(),
        target_id: target_id.into(),
        data: data.into(),
    }
}

async fn append_n(url: &str, n: usize) {
    let mut c = connect(url).await;
    for i in 0..n {
        let tx = c.transaction().await.unwrap();
        let data = audit::data(&serde_json::json!({ "i": i, "note": "<quoted & escaped>" }));
        audit::append(
            &tx,
            COMPANY,
            entry(&Actor::owner(), "test.recorded", &i.to_string(), &data),
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
}

#[tokio::test]
async fn the_chain_verifies_and_pages() {
    let url = fresh_db().await;
    append_n(&url, 5).await;
    let c = connect(&url).await;
    let v = audit::verify(&c, COMPANY).await.unwrap();
    assert!(v.ok && v.events == 5 && v.head.len() == 64, "{v:?}");

    let newest = audit::list(&c, COMPANY, 0, 2).await.unwrap();
    assert_eq!(newest.iter().map(|e| e.seq).collect::<Vec<_>>(), [5, 4]);
    let older = audit::list(&c, COMPANY, newest[1].seq, 100).await.unwrap();
    assert_eq!(older.iter().map(|e| e.seq).collect::<Vec<_>>(), [3, 2, 1]);
    assert_eq!(
        older[1].data, r#"{"i":1,"note":"\u003cquoted \u0026 escaped\u003e"}"#,
        "data is stored as Go stores it"
    );
    // Another company's chain is its own, from 1.
    assert!(
        audit::list(&c, "0196f6a2-0000-7000-8000-000000000002", 0, 10)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn empty_data_is_recorded_as_an_empty_object() {
    let url = fresh_db().await;
    let mut c = connect(&url).await;
    let tx = c.transaction().await.unwrap();
    let e = audit::append(&tx, COMPANY, entry(&Actor::owner(), "x.y", "1", ""))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!((e.seq, e.data.as_str()), (1, "{}"));
    assert_eq!(
        e.prev_hash,
        vec![0u8; 32],
        "the first event chains from zeros"
    );
}

#[tokio::test]
async fn an_event_rolls_back_with_its_transaction() {
    let url = fresh_db().await;
    let mut c = connect(&url).await;
    let tx = c.transaction().await.unwrap();
    audit::append(&tx, COMPANY, entry(&Actor::owner(), "x.y", "1", ""))
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    let v = audit::verify(&c, COMPANY).await.unwrap();
    assert!(v.ok && v.events == 0, "{v:?}");
}

#[tokio::test]
async fn tampering_is_detected() {
    for (name, sql, broken_at) in [
        (
            "payload edited",
            "UPDATE audit_events SET data = '{\"i\":99}' WHERE seq = 3",
            3,
        ),
        (
            "actor changed",
            "UPDATE audit_events SET actor_id = 'someone' WHERE seq = 2",
            2,
        ),
        ("event removed", "DELETE FROM audit_events WHERE seq = 4", 5),
        (
            "history rewound",
            "DELETE FROM audit_events WHERE seq >= 1 AND seq <= 2",
            3,
        ),
    ] {
        let url = fresh_db().await;
        append_n(&url, 5).await;
        let c = connect(&url).await;
        // The table refuses changes even to its owner; the tests are the
        // attacker who turned that guard off.
        c.batch_execute(&format!(
            "ALTER TABLE audit_events DISABLE TRIGGER USER; {sql}; ALTER TABLE audit_events ENABLE TRIGGER USER"
        ))
        .await
        .unwrap();
        let v = audit::verify(&c, COMPANY).await.unwrap();
        assert!(
            !v.ok && v.broken_at == broken_at && !v.reason.is_empty(),
            "{name}: {v:?}"
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn concurrent_appends_keep_one_chain() {
    let url = fresh_db().await;
    let mut tasks = tokio::task::JoinSet::new();
    for i in 0..20 {
        let url = url.clone();
        tasks.spawn(async move {
            let mut c = connect(&url).await;
            let tx = c.transaction().await.unwrap();
            audit::append(
                &tx,
                COMPANY,
                entry(&Actor::owner(), "test.recorded", &i.to_string(), ""),
            )
            .await
            .unwrap();
            tx.commit().await.unwrap();
        });
    }
    while let Some(done) = tasks.join_next().await {
        done.unwrap();
    }
    let v = audit::verify(&connect(&url).await, COMPANY).await.unwrap();
    assert!(v.ok && v.events == 20, "{v:?}");
}

/// tests/go-events.json: events a Go program wrote, with the hashes it
/// computed, over data chosen to exercise the rules of its JSON encoding.
/// Each is checked on its own, from the previous hash it recorded.
#[test]
fn hashes_a_go_program_wrote_are_reproduced() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/go-events.json");
    let rows: Vec<serde_json::Value> =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(rows.len(), 4);
    for row in rows {
        let e = event_of(&row);
        assert_eq!(
            audit::hex(&audit::compute_hash(&e.prev_hash, &e)),
            audit::hex(&e.hash),
            "event {}: the hash differs from Go's. Canonical encoding: {}",
            e.seq,
            audit::canonical(&e)
        );
    }
}

fn event_of(row: &serde_json::Value) -> Event {
    let s = |k: &str| row[k].as_str().unwrap().to_string();
    let unhex = |k: &str| {
        let h = s(k);
        (0..h.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap())
            .collect()
    };
    Event {
        company_id: s("company_id"),
        seq: row["seq"].as_i64().unwrap(),
        occurred_at: DateTime::parse_from_rfc3339(&s("occurred_at"))
            .unwrap()
            .with_timezone(&Utc),
        actor: Actor {
            kind: s("actor_kind"),
            id: s("actor_id"),
        },
        action: s("action"),
        target_kind: s("target_kind"),
        target_id: s("target_id"),
        data: s("data"),
        prev_hash: unhex("prev_hash"),
        hash: unhex("hash"),
    }
}

/// Words in any field, case ignored, each group required; an area; who
/// acted; a `%` matching only itself.
#[tokio::test]
async fn the_log_is_searched_and_filtered() {
    let url = fresh_db().await;
    let agent = Actor {
        kind: "agent".into(),
        id: "researcher-id".into(),
    };
    let mut c = connect(&url).await;
    let tx = c.transaction().await.unwrap();
    for (actor, action, target, data) in [
        (
            &agent,
            "work.submitted",
            "task-1",
            r#"{"note":"filed three sources"}"#,
        ),
        (
            &agent,
            "memory.promoted",
            "researcher-id",
            r#"{"to":"team"}"#,
        ),
        (
            &Actor::owner(),
            "work.reviewed",
            "task-1",
            r#"{"decision":"accepted 100%"}"#,
        ),
    ] {
        audit::append(&tx, COMPANY, entry(actor, action, target, data))
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();

    let find = async |f: Filter| -> Vec<String> {
        audit::search(&c, COMPANY, 0, 50, &f)
            .await
            .unwrap()
            .into_iter()
            .map(|e| e.action)
            .collect()
    };
    let words = |ws: &[&[&str]]| -> Vec<Vec<String>> {
        ws.iter()
            .map(|g| g.iter().map(|w| w.to_string()).collect())
            .collect()
    };
    assert_eq!(
        find(Filter {
            words: words(&[&["SOURCES"]]),
            ..Default::default()
        })
        .await,
        ["work.submitted"]
    );
    // Both groups must match, in any field.
    assert_eq!(
        find(Filter {
            words: words(&[&["task-1"], &["accepted"]]),
            ..Default::default()
        })
        .await,
        ["work.reviewed"]
    );
    assert_eq!(
        find(Filter {
            areas: vec!["work".into()],
            actor_kind: Some("agent".into()),
            ..Default::default()
        })
        .await,
        ["work.submitted"]
    );
    // A % is a percent sign, not "anything".
    assert_eq!(
        find(Filter {
            words: words(&[&["100%"]]),
            ..Default::default()
        })
        .await,
        ["work.reviewed"]
    );
    assert!(
        find(Filter {
            words: words(&[&["%"], &["three"]]),
            ..Default::default()
        })
        .await
        .is_empty()
    );
    let areas = audit::areas(&c, COMPANY).await.unwrap();
    assert!(
        areas.iter().any(|(a, n)| a == "work" && *n == 2),
        "{areas:?}"
    );
}

/// Several areas at once, and the routine left out: an application's own
/// connection calls and the key uses they cause, never an agent's.
#[tokio::test]
async fn areas_together_and_the_routine_left_out() {
    let url = fresh_db().await;
    let key = Actor {
        kind: "key".into(),
        id: "app-key".into(),
    };
    let broker = Actor {
        kind: "system".into(),
        id: "fella-broker".into(),
    };
    let agent = Actor {
        kind: "agent".into(),
        id: "researcher-id".into(),
    };
    let mut c = connect(&url).await;
    let tx = c.transaction().await.unwrap();
    for (actor, action, target, data) in [
        (
            &key,
            "connector.called",
            "github",
            r#"{"action":"github.issues","ok":true}"#,
        ),
        (
            &broker,
            "secret.used",
            "token",
            r#"{"holder":"key:app-key","tool":"github.issues"}"#,
        ),
        (
            &broker,
            "secret.used",
            "token",
            r#"{"holder":"run:r1","tool":"github.issues"}"#,
        ),
        (&agent, "tool.called", "r1", r#"{"tool":"github.issues"}"#),
        (&agent, "memory.written", "researcher-id", r#"{}"#),
    ] {
        audit::append(&tx, COMPANY, entry(actor, action, target, data))
            .await
            .unwrap();
    }
    tx.commit().await.unwrap();
    let find = async |f: Filter| -> Vec<String> {
        audit::search(&c, COMPANY, 0, 50, &f)
            .await
            .unwrap()
            .into_iter()
            .map(|e| format!("{}:{}", e.action, e.actor.kind))
            .collect()
    };
    assert_eq!(
        find(Filter {
            hide_routine: true,
            ..Default::default()
        })
        .await,
        [
            "memory.written:agent",
            "tool.called:agent",
            "secret.used:system"
        ]
    );
    assert_eq!(
        find(Filter {
            areas: vec!["tool".into(), "memory".into()],
            ..Default::default()
        })
        .await,
        ["memory.written:agent", "tool.called:agent"]
    );
    let counts = audit::area_counts(&c, COMPANY, None).await.unwrap();
    let secret = counts.iter().find(|a| a.area == "secret").unwrap();
    assert_eq!((secret.events, secret.routine), (2, 1));
    let connector = counts.iter().find(|a| a.area == "connector").unwrap();
    assert_eq!((connector.events, connector.routine), (1, 1));
}

/// RFC 0008: an application's events carry the caller as the chain's
/// actor and the actor it names in `by`; a batch is all or none.
#[tokio::test]
async fn an_applications_events_name_the_caller_and_keep_its_actor_in_data() {
    use agentfellows_control_plane::Error;
    use agentfellows_control_plane::app_events::{self, NewEvent};
    use serde_json::json;

    let url = fresh_db().await;
    let mut c = connect(&url).await;
    let key = Actor {
        kind: "key".into(),
        id: "k1".into(),
    };
    let event = |action: &str, who: &str, data: Option<serde_json::Value>| NewEvent {
        actor: Actor {
            kind: "person".into(),
            id: who.into(),
        },
        action: action.into(),
        target_kind: "page".into(),
        target_id: "home".into(),
        data,
    };

    let tx = c.transaction().await.unwrap();
    let recorded = app_events::record(
        &tx,
        &key,
        COMPANY,
        &[
            event("page.edited", "ada", Some(json!({ "title": "Home" }))),
            event("page.published", "grace", None),
        ],
    )
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(recorded.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2]);
    assert_eq!(recorded[0].actor, key);
    assert_eq!(
        recorded[0].data,
        r#"{"by":{"id":"ada","kind":"person"},"title":"Home"}"#
    );
    assert_eq!(recorded[1].data, r#"{"by":{"id":"grace","kind":"person"}}"#);
    assert!(audit::verify(&c, COMPANY).await.unwrap().ok);

    // The actor named is found by search, though the chain's is the key.
    let filter = Filter {
        words: vec![vec!["grace".into()]],
        ..Filter::default()
    };
    let found = audit::search(&c, COMPANY, 0, 10, &filter).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].actor, key);

    // A bad event in a batch appends none, and `by` is the server's.
    let tx = c.transaction().await.unwrap();
    let refused = app_events::record(
        &tx,
        &key,
        COMPANY,
        &[
            event("page.edited", "ada", None),
            event("page.edited", "ada", Some(json!({ "by": "someone else" }))),
        ],
    )
    .await;
    assert!(matches!(refused, Err(Error::Invalid(_))), "{refused:?}");
    tx.commit().await.unwrap();
    assert_eq!(audit::verify(&c, COMPANY).await.unwrap().events, 2);
}
