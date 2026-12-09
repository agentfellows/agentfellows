//! Agents' settings: checked against the project's profiles, tiers and
//! tool catalog and the agent's grade, kept as revisions, restored as new
//! ones.

mod common;

use agentfellows_control_plane::agents::{self, Settings, Tool};
use agentfellows_control_plane::audit::{self, Actor};
use agentfellows_control_plane::org::{self, GradeInput, Place, RoleInput};
use agentfellows_control_plane::profiles::{self, KIND_COMPATIBLE, Profile};
use agentfellows_control_plane::tiers::{self, Tier};
use agentfellows_control_plane::{Error, keys, people};
use common::{connect, fresh_runtime_db, pool};

struct Desk {
    url: String,
    project: String,
    profile: String,
    writer: String,
}

/// A project with a profile, tiers T1 and T2, three tools, a specialist grade
/// capped at T1 and $2 a day with two of the tools, a writer role, and an
/// agent of that grade and role.
async fn desk() -> Desk {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let owner = Actor::owner();
    let tx = c.transaction().await.unwrap();
    let project = keys::create_project(&tx, &owner, "Desk").await.unwrap().id;
    // A connector tool is one of a connector's actions; the others are the
    // application's own.
    for (name, kind, outside) in [
        ("web.search", "connector", true),
        ("posts.draft", "library", false),
        ("payments.send", "library", true),
    ] {
        agents::add_tool(
            &tx,
            &owner,
            &project,
            Tool {
                name: name.into(),
                kind: kind.into(),
                outside,
                ..Default::default()
            },
        )
        .await
        .unwrap();
    }
    let grade = org::put_grade(
        &tx,
        &owner,
        &project,
        None,
        GradeInput {
            slug: "specialist".into(),
            name: "Specialist".into(),
            level: 1,
            max_tier: Some(1),
            models: vec!["qwen*".into()],
            daily_budget_max: Some(2.0),
            tools: Some(vec!["web.search".into(), "posts.draft".into()]),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let role = org::put_role(
        &tx,
        &owner,
        &project,
        None,
        RoleInput {
            slug: "writer".into(),
            name: "Writer".into(),
            tools: vec!["posts.draft".into()],
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let writer = org::add_member(
        &tx,
        &owner,
        &project,
        "agent",
        None,
        Place {
            name: "Ben".into(),
            role_id: Some(role.id),
            grade_id: Some(grade.id),
            ..Default::default()
        },
    )
    .await
    .unwrap()
    .id;
    tx.commit().await.unwrap();

    let profile = profiles::Store::new(pool(&url))
        .create(
            &owner,
            &project,
            Profile {
                name: "Local".into(),
                kind: KIND_COMPATIBLE.into(),
                service_url: "http://127.0.0.1:7171".into(),
                key_env: "AW_LOCAL_KEY".into(),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .id;
    tiers::Store::new(pool(&url))
        .set(
            &owner,
            &project,
            2,
            Some(Tier {
                model: "qwen3:32b".into(),
                profile_id: profile.clone(),
                harness: "pi".into(),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    tiers::Store::new(pool(&url))
        .set(
            &owner,
            &project,
            1,
            Some(Tier {
                model: "qwen2.5:7b".into(),
                profile_id: profile.clone(),
                harness: "pi".into(),
                ..Default::default()
            }),
        )
        .await
        .unwrap();
    Desk {
        url,
        project,
        profile,
        writer,
    }
}

fn on_tier(t: i16) -> Settings {
    Settings {
        instructions: "You draft posts from the sources you are given.".into(),
        tier: Some(t),
        daily_budget_usd: 1.0,
        ..Default::default()
    }
}

#[tokio::test]
async fn settings_are_kept_as_revisions_and_restored_as_new_ones() {
    let d = desk().await;
    let mut c = connect(&d.url).await;
    let owner = Actor::owner();

    let tx = c.transaction().await.unwrap();
    let first = agents::revise(&tx, &owner, &d.project, &d.writer, on_tier(1))
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(first.revision, 1);
    assert_eq!(
        first.settings.tools,
        Some(vec!["posts.draft".to_string()]),
        "the role's tools"
    );
    assert_eq!(
        (first.settings.harness.as_str(), first.settings.run_minutes),
        ("pi", 15)
    );

    let tx = c.transaction().await.unwrap();
    let second = agents::revise(
        &tx,
        &owner,
        &d.project,
        &d.writer,
        Settings {
            profile_id: Some(d.profile.clone()),
            model: Some("qwen3:8b".into()),
            tier: None,
            tools: Some(vec!["web.search".into(), "posts.draft".into()]),
            daily_budget_usd: 2.0,
            ..on_tier(1)
        },
    )
    .await
    .unwrap();
    let restored = agents::restore(&tx, &owner, &d.project, &d.writer, 1)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!((second.revision, restored.revision), (2, 3));
    assert_eq!(restored.settings, first.settings);

    let current = agents::get(&c, &d.project, &d.writer).await.unwrap();
    assert_eq!(current.revision, 3);
    let history = agents::revisions(&c, &d.project, &d.writer).await.unwrap();
    assert_eq!(
        history.iter().map(|r| r.revision).collect::<Vec<_>>(),
        [3, 2, 1]
    );
    let revised = audit::list(&c, &d.project, 0, 50)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.action == "agent.revised")
        .count();
    assert_eq!(revised, 3);
}

#[tokio::test]
async fn the_grade_and_the_catalog_refuse_what_they_do_not_allow() {
    let d = desk().await;
    let mut c = connect(&d.url).await;
    let owner = Actor::owner();
    let cases = [
        (
            "a tier above the grade's",
            Settings {
                tier: Some(2),
                ..on_tier(1)
            },
            "may use tiers up to T1, not T2",
        ),
        (
            "more money than the grade holds",
            Settings {
                daily_budget_usd: 3.0,
                ..on_tier(1)
            },
            "at most $2 a day",
        ),
        (
            "a model the grade does not allow",
            Settings {
                tier: None,
                profile_id: Some(d.profile.clone()),
                model: Some("claude-opus".into()),
                ..on_tier(1)
            },
            "may not use the model claude-opus",
        ),
        (
            "a tool the grade may not be given",
            Settings {
                tools: Some(vec!["payments.send".into()]),
                ..on_tier(1)
            },
            "may not be given payments.send",
        ),
        (
            "a tool not in the catalog",
            Settings {
                tools: Some(vec!["email.send".into()]),
                ..on_tier(1)
            },
            "email.send is not in the project's tool catalog",
        ),
        (
            "both a tier and a profile",
            Settings {
                profile_id: Some(d.profile.clone()),
                model: Some("qwen2.5:7b".into()),
                ..on_tier(1)
            },
            "not both",
        ),
        (
            "neither",
            Settings {
                tier: None,
                ..on_tier(1)
            },
            "runs on a tier, or on a provider profile",
        ),
        (
            "an effort the Messages API does not have",
            Settings {
                effort: Some("deep".into()),
                ..on_tier(1)
            },
            "the effort is one of low, medium, high, xhigh, max",
        ),
        (
            "a bad host",
            Settings {
                hosts: vec!["127.0.0.1".into()],
                ..on_tier(1)
            },
            "not a host name",
        ),
    ];
    for (what, settings, says) in cases {
        let tx = c.transaction().await.unwrap();
        let err = agents::revise(&tx, &owner, &d.project, &d.writer, settings)
            .await
            .unwrap_err();
        assert!(
            matches!(err, Error::Invalid(_)) && err.to_string().contains(says),
            "{what}: {err}"
        );
    }
    // Several problems are listed together.
    let tx = c.transaction().await.unwrap();
    let err = agents::revise(
        &tx,
        &owner,
        &d.project,
        &d.writer,
        Settings {
            daily_budget_usd: 3.0,
            tools: Some(vec!["payments.send".into()]),
            ..on_tier(1)
        },
    )
    .await
    .unwrap_err();
    assert!(
        err.to_string().contains("$2") && err.to_string().contains("payments.send"),
        "{err}"
    );
    drop(tx);

    // A person is not an agent.
    let tx = c.transaction().await.unwrap();
    let invited = people::invite(&tx, &owner, &d.project, "Rosa", people::Role::Admin)
        .await
        .unwrap();
    let rosa = org::add_member(
        &tx,
        &owner,
        &d.project,
        "person",
        Some(&invited.person.id),
        Place::default(),
    )
    .await
    .unwrap();
    let err = agents::revise(&tx, &owner, &d.project, &rosa.id, on_tier(1))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("is a person"), "{err}");
}
