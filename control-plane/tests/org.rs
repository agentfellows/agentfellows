//! The organisation: grades and roles the application defines, groups,
//! members and reporting lines, and every rule over the tree refusing a
//! change that breaks it, with the change undone.

mod common;

use agentfellows_control_plane::audit::{self, Actor};
use agentfellows_control_plane::org::{self, GradeInput, GroupInput, Place, RoleInput};
use agentfellows_control_plane::{Error, keys, people};
use common::{connect, fresh_runtime_db};
use tokio_postgres::Client;

async fn new_project(c: &mut Client, name: &str) -> String {
    let tx = c.transaction().await.unwrap();
    let p = keys::create_project(&tx, &Actor::owner(), name)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    p.id
}

fn lead_grade() -> GradeInput {
    GradeInput {
        slug: "lead_specialist".into(),
        name: "Lead Specialist".into(),
        description: "Leads a piece of work in a team".into(),
        level: 3,
        max_tier: Some(2),
        models: vec!["qwen2.5:7b".into(), "deepseek-*".into()],
        default_model: Some("deepseek-chat".into()),
        daily_budget_max: Some(5.0),
        tools: Some(vec!["web.search".into(), "posts.draft".into()]),
        may_decide: vec![],
    }
}

fn place(name: &str) -> Place {
    Place {
        name: name.into(),
        ..Default::default()
    }
}

/// Runs one change in a transaction of its own and commits it when it
/// succeeds. A macro, not a function: the change borrows the transaction
/// it makes, which a plain closure cannot return. Used for every change
/// below.
macro_rules! commit {
    ($c:expr, |$tx:ident| $body:expr) => {{
        let $tx = $c.transaction().await.unwrap();
        let out = $body.await;
        if out.is_ok() {
            $tx.commit().await.unwrap();
        }
        out
    }};
}

#[tokio::test]
async fn grades_and_roles_are_the_applications_own() {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let project = new_project(&mut c, "Desk").await;
    let owner = Actor::owner();

    let grade = commit!(c, |tx| org::put_grade(
        &tx,
        &owner,
        &project,
        None,
        lead_grade()
    ))
    .unwrap();
    assert!(grade.allows_model("qwen2.5:7b") && grade.allows_model("deepseek-reasoner"));
    assert!(!grade.allows_model("claude-opus"));
    assert!(grade.allows_tool("web.search") && !grade.allows_tool("payments.send"));

    for bad in [
        GradeInput {
            slug: "Lead".into(),
            ..lead_grade()
        },
        GradeInput {
            level: 101,
            ..lead_grade()
        },
        GradeInput {
            max_tier: Some(6),
            ..lead_grade()
        },
        GradeInput {
            daily_budget_max: Some(0.0),
            ..lead_grade()
        },
        GradeInput {
            default_model: Some("claude-opus".into()),
            ..lead_grade()
        },
    ] {
        let err = commit!(c, |tx| org::put_grade(&tx, &owner, &project, None, bad)).unwrap_err();
        assert!(matches!(err, Error::Invalid(_)), "{err}");
    }
    let again = commit!(c, |tx| org::put_grade(
        &tx,
        &owner,
        &project,
        None,
        lead_grade()
    ))
    .unwrap_err();
    assert!(matches!(again, Error::Exists(_)), "{again}");

    // Replaced in place, same slug.
    let changed = commit!(c, |tx| org::put_grade(
        &tx,
        &owner,
        &project,
        Some(&grade.id),
        GradeInput {
            max_tier: Some(3),
            ..lead_grade()
        }
    ))
    .unwrap();
    assert_eq!(changed.input.max_tier, Some(3));

    let role = commit!(c, |tx| org::put_role(
        &tx,
        &owner,
        &project,
        None,
        RoleInput {
            slug: "writer".into(),
            name: "Writer".into(),
            tools: vec!["posts.draft".into()],
            ..Default::default()
        }
    ))
    .unwrap();
    assert_eq!(role.input.settings, serde_json::json!({}));
    assert_eq!(org::roles(&c, &project).await.unwrap().len(), 1);
    assert_eq!(org::grades(&c, &project).await.unwrap().len(), 1);
}

#[tokio::test]
async fn the_tree_is_built_and_its_rules_refuse_what_breaks_them() {
    let url = fresh_runtime_db().await;
    let mut c = connect(&url).await;
    let project = new_project(&mut c, "Desk").await;
    let owner = Actor::owner();

    let marketing = commit!(c, |tx| org::put_group(
        &tx,
        &owner,
        &project,
        None,
        GroupInput {
            name: "Marketing".into(),
            ..Default::default()
        }
    ))
    .unwrap();
    let social = commit!(c, |tx| org::put_group(
        &tx,
        &owner,
        &project,
        None,
        GroupInput {
            name: "Social".into(),
            parent_id: Some(marketing.id.clone()),
            ..Default::default()
        }
    ))
    .unwrap();

    // A person member, from the project's people.
    let invited = commit!(c, |tx| people::invite(
        &tx,
        &owner,
        &project,
        "Rosa",
        people::Role::Admin
    ))
    .unwrap();
    let rosa = commit!(c, |tx| org::add_member(
        &tx,
        &owner,
        &project,
        "person",
        Some(&invited.person.id),
        Place {
            group_id: Some(marketing.id.clone()),
            ..place("")
        }
    ))
    .unwrap();
    assert_eq!(rosa.place.name, "Rosa", "a person's name by default");

    let lead = commit!(c, |tx| org::add_member(
        &tx,
        &owner,
        &project,
        "agent",
        None,
        Place {
            group_id: Some(social.id.clone()),
            manager_id: Some(rosa.id.clone()),
            ..place("Ada")
        }
    ))
    .unwrap();
    let writer = commit!(c, |tx| org::add_member(
        &tx,
        &owner,
        &project,
        "agent",
        None,
        Place {
            group_id: Some(social.id.clone()),
            manager_id: Some(lead.id.clone()),
            ..place("Ben")
        }
    ))
    .unwrap();

    // Ada leads Social, of which she is a member.
    commit!(c, |tx| org::put_group(
        &tx,
        &owner,
        &project,
        Some(&social.id),
        GroupInput {
            lead_id: Some(lead.id.clone()),
            ..social.input.clone()
        }
    ))
    .unwrap();

    // Each rule refuses, and the change is undone with its transaction.
    let cycle = commit!(c, |tx| org::move_member(
        &tx,
        &owner,
        &project,
        &rosa.id,
        Place {
            manager_id: Some(writer.id.clone()),
            group_id: Some(marketing.id.clone()),
            ..place("Rosa")
        }
    ))
    .unwrap_err();
    assert!(
        cycle.to_string().contains("answers to themself"),
        "Rosa answering to Ben, who answers to Ada, who answers to Rosa: {cycle}"
    );
    let marketing_inside_social = commit!(c, |tx| org::put_group(
        &tx,
        &owner,
        &project,
        Some(&marketing.id),
        GroupInput {
            parent_id: Some(social.id.clone()),
            ..marketing.input.clone()
        }
    ))
    .unwrap_err();
    assert!(
        marketing_inside_social
            .to_string()
            .contains("inside itself"),
        "{marketing_inside_social}"
    );
    let lead_elsewhere = commit!(c, |tx| org::put_group(
        &tx,
        &owner,
        &project,
        Some(&marketing.id),
        GroupInput {
            lead_id: Some(writer.id.clone()),
            ..marketing.input.clone()
        }
    ))
    .unwrap_err();
    assert!(
        lead_elsewhere.to_string().contains("is not a member of it"),
        "{lead_elsewhere}"
    );
    let moved_away = commit!(c, |tx| org::move_member(
        &tx,
        &owner,
        &project,
        &lead.id,
        Place {
            group_id: Some(marketing.id.clone()),
            manager_id: Some(rosa.id.clone()),
            ..place("Ada")
        }
    ))
    .unwrap_err();
    assert!(
        moved_away.to_string().contains("Ada leads Social"),
        "the lead cannot leave: {moved_away}"
    );
    let twice = commit!(c, |tx| org::add_member(
        &tx,
        &owner,
        &project,
        "agent",
        None,
        place("ben")
    ))
    .unwrap_err();
    assert!(matches!(twice, Error::Exists(_)), "{twice}");
    let missing = commit!(c, |tx| org::add_member(
        &tx,
        &owner,
        &project,
        "agent",
        None,
        Place {
            group_id: Some("0196f6a2-0000-7000-8000-0000000000ff".into()),
            ..place("Cleo")
        }
    ))
    .unwrap_err();
    assert!(matches!(missing, Error::Invalid(_)), "{missing}");

    // Another project's grade is refused.
    let other = new_project(&mut c, "Other").await;
    let foreign = commit!(c, |tx| org::put_grade(
        &tx,
        &owner,
        &other,
        None,
        lead_grade()
    ))
    .unwrap();
    let crossed = commit!(c, |tx| org::move_member(
        &tx,
        &owner,
        &project,
        &writer.id,
        Place {
            group_id: Some(social.id.clone()),
            manager_id: Some(lead.id.clone()),
            grade_id: Some(foreign.id.clone()),
            ..place("Ben")
        }
    ))
    .unwrap_err();
    assert!(
        crossed.to_string().contains("another project's"),
        "{crossed}"
    );

    // Nothing refused was kept.
    let members = org::members(&c, &project).await.unwrap();
    assert_eq!(members.len(), 3);
    let rosa_now = members.iter().find(|m| m.id == rosa.id).unwrap();
    assert_eq!(rosa_now.place.manager_id, None);
    let actions: Vec<String> = audit::list(&c, &project, 0, 50)
        .await
        .unwrap()
        .into_iter()
        .map(|e| e.action)
        .collect();
    assert_eq!(
        actions.iter().filter(|a| a.starts_with("member.")).count(),
        3,
        "three added, none refused recorded: {actions:?}"
    );
}
